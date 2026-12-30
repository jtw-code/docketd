"""Disposable public-release fixtures. No real repository or credentials."""

import base64
import hashlib
import json
from pathlib import Path
import runpy
import shutil
import subprocess
import sys
import tempfile
import unittest


VERSION = "1.2.3"
TAG = "v" + VERSION
URL = "https://github.com/jtw-code/docketed"
SCRIPT = Path("/source/scripts/release/assemble.py")
PLATFORMS = {
    "darwin-aarch64": "docketed-1.2.3-darwin-aarch64.app.tar.gz",
    "windows-x86_64": "docketed-1.2.3-windows-x86_64-setup.exe",
    "linux-x86_64": "docketed-1.2.3-linux-x86_64.AppImage",
}


def write(path, value):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(value) if isinstance(value, dict) else value)


def sha(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def wrap(path):
    return base64.b64encode(path.read_bytes()).decode("ascii")


class Release(unittest.TestCase):
    def run_cmd(self, *args):
        return subprocess.run(args, cwd=self.repo, capture_output=True, check=True, text=True).stdout.strip()

    def git(self, *args):
        return self.run_cmd("git", *args)

    def sign(self, asset, key="fixture", *options):
        raw = self.root / "minisig"
        self.run_cmd("minisign", "-S", "-s", self.root / key, "-m", asset, "-x", raw, *options)
        write(asset.with_name(asset.name + ".sig"), wrap(raw))

    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.repo = self.root / "checkout"
        self.inbox = self.root / "in"
        self.output = self.root / "out"
        self.repo.mkdir()
        self.inbox.mkdir()
        for key in ("fixture", "wrong"):
            self.run_cmd("minisign", "-G", "-W", "-s", self.root / key, "-p", self.root / (key + ".pub"))
        self.key = wrap(self.root / "fixture.pub")
        self.git("init", "-b", "main")
        self.git("config", "user.name", "Disposable Fixture")
        self.git("config", "user.email", "fixture@example.invalid")
        self.remote = self.root / "synthetic.git"
        self.git("config", "url." + self.remote.as_uri() + ".insteadOf", URL + ".git")
        self.script = self.repo / "scripts/release/assemble.py"
        self.script.parent.mkdir(parents=True)
        shutil.copyfile(SCRIPT, self.script)
        write(self.repo / "Cargo.toml", '''[workspace]
members=["apps/server","src-tauri","crates/*"]
[workspace.package]
version="1.2.3"
''')
        lock = "version = 4\n"
        for member, path in [("docketed-server", "apps/server"), ("docketed", "src-tauri"), ("lib", "crates/lib")]:
            write(self.repo / path / "Cargo.toml", f'[package]\nname="{member}"\nversion.workspace=true\n')
            lock += f'[[package]]\nname="{member}"\nversion="1.2.3"\n'
        write(self.repo / "Cargo.lock", lock)
        write(self.repo / "package.json", {"version": VERSION})
        write(self.repo / "package-lock.json", {"version": VERSION, "packages": {"": {"version": VERSION}}})
        write(self.repo / "src-tauri/tauri.conf.json", {
            "version": VERSION, "bundle": {"createUpdaterArtifacts": True},
            "plugins": {"updater": {"pubkey": self.key, "endpoints": [URL + "/releases/latest/download/latest.json"]}}
        })
        self.snapshot()
        for target, asset in PLATFORMS.items():
            file = self.inbox / asset
            write(file, "synthetic updater " + target)
            self.sign(file)
            extension = ".exe" if "windows" in target else ""
            write(self.inbox / ("docketed-server-1.2.3-" + target + extension), "synthetic server " + target)
        write(self.inbox / "docketed-1.2.3-darwin-aarch64.dmg", "synthetic installer")
        write(self.inbox / "docketed-1.2.3-linux-x86_64.deb", "synthetic package")
        self.report = {
            "tag": TAG, "commit": self.commit, "pub_date": "2026-01-31T14:22:11Z",
            "notes": "Fixture release\nTwo lines of news.",
            "platforms": [{"target": t, "version": VERSION, "commit": self.commit,
                           "server_version": "docketed-server 1.2.3", "verified": True} for t in PLATFORMS],
            "sha256": {p.name: sha(p) for p in self.inbox.iterdir()},
        }
        self.image()
        self.attest()

    def snapshot(self):
        self.git("add", ".")
        self.git("commit", "-m", "Synthetic fixture")
        self.commit = self.git("rev-parse", "HEAD")
        if self.remote.exists():
            shutil.rmtree(self.remote)
        self.git("clone", "--bare", self.repo, self.remote)

    def image(self, version=VERSION):
        config = self.inbox / "image-config.json"
        manifest = self.inbox / "image-manifest.json"
        write(config, {"config": {"Labels": {"org.opencontainers.image.version": version,
                                              "org.opencontainers.image.revision": self.commit}}})
        write(manifest, {"schemaVersion": 2, "config": {"digest": "sha256:" + sha(config)}, "layers":[{}]})
        self.report["image"] = "registry.example/docketed-server:1.2.3@sha256:" + sha(manifest)

    def attest(self):
        path = self.inbox / "release.json"
        write(path, self.report)
        self.sign(path)

    def assemble(self, failure=None, tag=TAG):
        result = subprocess.run([sys.executable, "-B", "-I", self.script, tag, self.inbox, self.output],
                                cwd=self.root, capture_output=True, text=True)
        if failure:
            self.assertNotEqual(result.returncode, 0)
            self.assertIn(failure, result.stderr)
            self.assertFalse(self.output.exists())
            self.assertFalse(list(self.root.glob(".release-*")))
        else:
            self.assertEqual(result.returncode, 0, result.stderr)

    def test_exact_feed_and_draft_arguments(self):
        write(self.inbox / "do-not-upload", "synthetic extra")
        self.assemble()
        manifest = json.loads((self.output / "latest.json").read_text())
        self.assertEqual(manifest, {
            "notes": self.report["notes"], "version": VERSION, "pub_date": self.report["pub_date"],
            "platforms": {t: {"url": URL + "/releases/download/" + TAG + "/" + file,
                              "signature": (self.inbox / (file + ".sig")).read_text()}
                          for t, file in PLATFORMS.items()},
        })
        names = set(self.report["sha256"]) | {
            "latest.json", "release.json", "release.json.sig", "release-notes.txt", "image.txt", "SHA256SUMS"}
        self.assertEqual({p.name for p in self.output.iterdir()}, names)
        expected = "".join(sha(self.output / name) + "  " + name + "\n"
                           for name in sorted(names - {"SHA256SUMS"}))
        self.assertEqual((self.output / "SHA256SUMS").read_text(), expected)
        self.assertEqual((self.output / "image.txt").read_text().strip(), self.report["image"])
        # Inspect argv only. No GitHub CLI, network, authentication or upload.
        plan = runpy.run_path(str(self.script))["draft_command"](TAG, self.commit, names)
        self.assertEqual(plan[:4], ["gh", "release", "create", TAG])
        self.assertIn("--draft", plan)
        self.assertEqual(plan[plan.index("--repo") + 1], URL.removeprefix("https://"))
        self.assertEqual(plan[plan.index("--target") + 1], self.commit)
        self.assertEqual(set(plan[-len(names):]), names)

    def test_stable_clean_pushed_source(self):
        for tag in ("v1.2", "1.2.3", "v01.2.3", "v1.2.3-rc.1", "v1.2.3+dev"):
            self.assemble("Expected stable tag", tag)
        write(self.repo / "local", "change")
        self.assemble("Dirty release")
        self.git("add", "local")
        self.git("commit", "-m", "Unpublished synthetic change")
        self.assemble("pushed main")
        self.git("--git-dir=" + str(self.remote), "tag", "v2.0.0")
        self.assemble("downgrade")

    def test_versions_and_key(self):
        for file, old, replacement, message in [
            ("package-lock.json", VERSION, "1.0.0", "npm"),
            ("src-tauri/tauri.conf.json", VERSION, "1.0.0", "Tauri"),
            ("apps/server/Cargo.toml", "version.workspace=true", 'version="1.2.4"', "inherit"),
            ("Cargo.lock", VERSION, "1.0.0", "Cargo.lock"),
            ("Cargo.toml", VERSION, "1.0.0", "workspace version"),
            ("src-tauri/tauri.conf.json", self.key, "", "pinned Tauri"),
        ]:
            with self.subTest(file=file):
                path = self.repo / file
                content = path.read_text()
                write(path, content.replace(old, replacement))
                self.snapshot()
                self.assemble(message)
                write(path, content)

    def test_wrong_key_tampering_and_missing_files(self):
        path = self.inbox / PLATFORMS["windows-x86_64"]
        original = path.read_bytes()
        write(path, "modified")
        self.assemble("SHA-256 mismatch")
        path.unlink()
        self.assemble("Expected regular file")
        path.symlink_to(self.root / "wrong")
        self.assemble("Expected regular file")
        path.unlink()
        path.write_bytes(original)
        self.sign(path, "wrong")
        self.report["sha256"][path.name + ".sig"] = sha(self.inbox / (path.name + ".sig"))
        self.attest()
        self.assemble("Signature verification failed for " + path.name)
        write(self.inbox / "release.json", {})
        self.assemble("Signature verification failed for release.json")

    def test_signed_version_and_encoded_signature_envelope(self):
        path = self.inbox / PLATFORMS["linux-x86_64"]
        signature = self.inbox / (path.name + ".sig")
        self.sign(path, "fixture", "-t", "file:fixture\tversion:0.1.0")
        self.report["sha256"][signature.name] = sha(signature)
        self.attest()
        self.assemble("Signed version mismatch")
        self.sign(path, "fixture", "-t", "file:fixture\tversion:1.2.3")
        decoded = base64.b64decode(signature.read_text())
        write(signature, base64.b64encode(decoded.replace(b"file:fixture", b"file:edited")).decode())
        self.report["sha256"][signature.name] = sha(signature)
        self.attest()
        self.assemble("Signature verification failed")
        write(signature, "not-base64!")
        self.report["sha256"][signature.name] = sha(signature)
        self.attest()
        self.assemble("Invalid base64 signature")
        signature.unlink()
        self.assemble("Expected regular file")

    def test_malformed_report_and_unsafe_destination(self):
        self.report["notes"] = " "
        self.attest()
        self.assemble("release notes")
        self.report["notes"] = "Notes"
        self.report["tag"] = "v1.2.4"
        self.attest()
        self.assemble("Report tag")
        self.output = self.repo / "out"
        self.assemble("outside the source")

    def test_desktop_channel_limits(self):
        path = self.inbox / PLATFORMS["linux-x86_64"]
        with path.open("wb") as f:
            f.truncate(256 * 1024 * 1024 + 1)
        self.assemble("Invalid size for " + path.name)
        config = self.repo / "src-tauri/tauri.conf.json"
        data = json.loads(config.read_text())
        data["plugins"]["updater"]["dangerousInsecureTransportProtocol"] = True
        write(config, data)
        self.snapshot()
        self.assemble("Expected Tauri v2 updater artifacts")

    def test_platforms_and_docker(self):
        record = self.report["platforms"][0]
        for field, value, message in [
            ("target", "linux-x86_64", "duplicate platform"),
            ("commit", "0" * 40, "native report"),
            ("verified", False, "native report"),
            ("server_version", "docketed-server 0.1.2", "native report"),
        ]:
            with self.subTest(field=field):
                old = record[field]
                record[field] = value
                self.attest()
                self.assemble(message)
                record[field] = old
        self.image("0.1.1")
        self.attest()
        self.assemble("Docker version")
        write(self.inbox / "image-config.json", {})
        self.assemble("Image config digest")
        self.report["platforms"].pop()
        self.attest()
        self.assemble("Missing platform")


if __name__ == "__main__":
    unittest.main(verbosity=2)
