#!/usr/bin/env python3
"""Verify one stable docketed release and stage only allowlisted public files."""

import argparse
import base64
from datetime import datetime
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
import tomllib


ROOT = Path(__file__).resolve().parents[2]
REPO = "jtw-code/docketed"
REMOTE = f"https://github.com/{REPO}"
TAG = re.compile(r"v(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)")
TARGETS = {
    "darwin-aarch64": (".app.tar.gz", ".dmg"),
    "windows-x86_64": ("-setup.exe", None),
    "linux-x86_64": (".AppImage", ".deb"),
}


class Invalid(ValueError):
    pass


def require(condition, message):
    if not condition:
        raise Invalid(message)


def unique(entries):
    obj = {}
    for key, value in entries:
        require(key not in obj, "Duplicate JSON key")
        obj[key] = value
    return obj


def read_json(path):
    return json.loads(path.read_text("utf-8"), object_pairs_hook=unique)


def git(*args):
    return subprocess.run(
        ["git", *args], cwd=ROOT, check=True, capture_output=True,
        env={**os.environ, "GIT_TERMINAL_PROMPT": "0"}, text=True,
    ).stdout.strip()


def source(tag):
    match = TAG.fullmatch(tag)
    require(match, "Expected stable tag vX.Y.Z")
    version = tuple(map(int, match.groups()))
    require(not git("status", "--porcelain=v1", "--untracked-files=all"), "Dirty release checkout")
    head = git("rev-parse", "--verify", "HEAD")
    require(not git("tag", "--list", tag), "Local tag already exists")
    # Check the actual public release repository, not a stale tracking branch.
    refs = git("-c", "credential.helper=", "ls-remote", "--refs", REMOTE + ".git",
               "refs/heads/main", "refs/tags/v*")
    main = None
    for line in refs.splitlines():
        commit, ref = line.split("\t")
        if ref == "refs/heads/main":
            main = commit
        existing = TAG.fullmatch(ref.removeprefix("refs/tags/"))
        if existing:
            require(tuple(map(int, existing.groups())) < version,
                    "Stable tag already exists or would downgrade the stable channel")
    require(main == head, "Release HEAD must equal pushed main")
    return head


def pinned_key(version):
    def tracked(name):
        # Read release inputs from the commit even if a worktree file is ignored.
        return git("show", f"HEAD:{name}")

    def config(name):
        return json.loads(tracked(name), object_pairs_hook=unique)

    workspace = tomllib.loads(tracked("Cargo.toml"))["workspace"]
    require(workspace["package"]["version"] == version, "Cargo workspace version mismatch")
    members = set()
    for pattern in workspace["members"]:
        for manifest in ROOT.glob(pattern + "/Cargo.toml"):
            path = manifest.relative_to(ROOT).as_posix()
            member = tomllib.loads(tracked(path))["package"]
            require(member["version"] == {"workspace": True}, f"{path} must inherit the version")
            members.add(member["name"])
    locked = [p for p in tomllib.loads(tracked("Cargo.lock"))["package"] if "source" not in p]
    require({"docketed", "docketed-server"} <= members
            and sorted(members) == sorted(p["name"] for p in locked)
            and all(p["version"] == version for p in locked), "Cargo.lock or server version mismatch")
    lock = config("package-lock.json")
    tauri = config("src-tauri/tauri.conf.json")
    require(all(v == version for v in (
        config("package.json")["version"], lock["version"], lock["packages"][""]["version"],
        tauri["version"])), "npm or Tauri version mismatch")
    updater = tauri.get("plugins", {}).get("updater", {})
    key = updater.get("pubkey")
    require(key, "Missing pinned Tauri updater public key")
    require(set(updater) == {"pubkey", "endpoints"}
            and tauri.get("bundle", {}).get("createUpdaterArtifacts") is True
            and updater.get("endpoints") == [REMOTE + "/releases/latest/download/latest.json"],
            "Expected Tauri v2 updater artifacts and the stable anonymous feed")
    return decode(key, "public key")


def decode(encoded, name):
    # Tauri wraps the complete textual minisign file in standard Base64.
    require(isinstance(encoded, str) and 0 < len(encoded) <= 8192, f"Invalid {name}")
    try:
        data = base64.b64decode(encoded, validate=True)
        data.decode("utf-8")
    except ValueError as exc:
        raise Invalid(f"Invalid base64 {name}") from exc
    require(base64.b64encode(data).decode("ascii") == encoded, f"Noncanonical {name}")
    lines = data.splitlines()
    require(len(lines) == (2 if name == "public key" else 4)
            and lines[0].startswith(b"untrusted comment: ")
            and (len(lines) == 2 or lines[2].startswith(b"trusted comment: ")),
            f"Invalid minisign {name}")
    return data


def verify(payload, key, version):
    encoded = payload.with_name(payload.name + ".sig").read_text("ascii").rstrip("\r\n")
    signature = key.with_name("signature")
    raw = decode(encoded, "signature")
    signature.write_bytes(raw)
    # Both file and trusted-comment verification belong to minisign.
    check = subprocess.run(
        ["minisign", "-V", "-p", str(key), "-x", str(signature), "-m", str(payload)],
        capture_output=True,
    )
    require(check.returncode == 0, f"Signature verification failed for {payload.name}")
    # Newer Tauri signers can also put the version in the trusted comment.
    comment = raw.decode("utf-8").splitlines()[2].removeprefix("trusted comment: ")
    versions = [s[8:] for s in comment.split("\t") if s.startswith("version:")]
    require(not versions or versions == [version], f"Signed version mismatch for {payload.name}")
    return encoded


def digest(path):
    with path.open("rb") as f:
        return hashlib.file_digest(f, "sha256").hexdigest()


def regular(path, limit=None):
    require(not path.is_symlink() and path.is_file(), f"Expected regular file {path.name}")
    size = path.stat().st_size
    require(size and (limit is None or size <= limit), f"Invalid size for {path.name}")
    return path


def image_evidence(incoming, ref, version, commit):
    # A single image manifest, not a multi-architecture index. Read labels
    # without running a foreign binary or including its config in the release.
    match = re.fullmatch(
        r"[a-z0-9][a-z0-9.-]*/(?:[a-z0-9._-]+/)*docketed-server:"
        + re.escape(version) + r"@sha256:([0-9a-f]{64})", ref)
    require(match, "Expected versioned docketed-server image with SHA-256 digest")
    manifest = regular(incoming / "image-manifest.json", 2**22).read_bytes()
    config = regular(incoming / "image-config.json", 2**22).read_bytes()
    require(hashlib.sha256(manifest).hexdigest() == match[1], "Image manifest digest mismatch")
    image = json.loads(manifest, object_pairs_hook=unique)
    require(image["schemaVersion"] == 2 and image["layers"]
            and image["config"]["digest"] == "sha256:" + hashlib.sha256(config).hexdigest(),
            "Image config digest mismatch")
    labels = json.loads(config, object_pairs_hook=unique)["config"]["Labels"]
    require(labels["org.opencontainers.image.version"] == version
            and labels["org.opencontainers.image.revision"] == commit,
            "Docker version or commit mismatch")


def check_report(report, tag, commit):
    require(set(report) == {"tag", "commit", "pub_date", "notes", "image", "platforms", "sha256"},
            "Unexpected release report fields")
    require(report["tag"] == tag and report["commit"] == commit, "Report tag or commit mismatch")
    date = report["pub_date"]
    fmt = "%Y-%m-%dT%H:%M:%SZ"
    require(datetime.strptime(date, fmt).strftime(fmt) == date, "Expected a UTC publication date")
    notes = report["notes"]
    require(isinstance(notes, str) and notes.strip() and len(notes) <= 16384
            and all(c.isprintable() or c == "\n" for c in notes), "Expected plain-text release notes")
    seen = set()
    for item in report["platforms"]:
        target = item["target"]
        require(target in TARGETS and target not in seen, "Unknown or duplicate platform")
        seen.add(target)
        require(set(item) == {"target", "commit", "version", "server_version", "verified"}
                and item["commit"] == commit and item["version"] == tag[1:]
                and item["server_version"] == "docketed-server " + tag[1:]
                and item["verified"] is True, f"Unverified or mismatched native report for {target}")
    require(seen == set(TARGETS), "Missing platform")


def artifacts(version):
    for target, (suffix, manual) in TARGETS.items():
        stem = f"docketed-{version}-{target}"
        yield stem + suffix, target
        if manual:
            yield stem + manual, None
        extension = ".exe" if target == "windows-x86_64" else ""
        yield f"docketed-server-{version}-{target}{extension}", None


def assemble(incoming, stage, key, tag, commit):
    def copy(name, limit=None):
        path = stage / name
        shutil.copyfile(regular(incoming / name, limit), path)
        return path

    release = copy("release.json", 65536)
    copy("release.json.sig", 8192)
    verify(release, key, tag[1:])
    report = read_json(release)
    check_report(report, tag, commit)
    version = tag[1:]
    image_evidence(incoming, report["image"], version, commit)
    payloads = dict(artifacts(version))
    expected = set(payloads) | {file + ".sig" for file, target in payloads.items() if target}
    sums = report["sha256"]
    require(set(sums) == expected, "Incomplete or unexpected checksum inventory")
    for name in sorted(expected):
        # Match the desktop's download cap. Manual packages and standalone
        # servers stay outside the in-app update channel.
        limit = 256 * 1024 * 1024 if payloads.get(name) else None
        path = copy(name, 8192 if name.endswith(".sig") else limit)
        require(digest(path) == sums[name], f"SHA-256 mismatch for {name}")
    platforms = {}
    for name, target in payloads.items():
        if target:
            platforms[target] = {
                "url": f"{REMOTE}/releases/download/{tag}/{name}",
                "signature": verify(stage / name, key, version),
            }
    manifest = {"version": version, "notes": report["notes"],
                "pub_date": report["pub_date"], "platforms": platforms}
    (stage / "latest.json").write_text(json.dumps(manifest, indent=2) + "\n", "utf-8")
    (stage / "release-notes.txt").write_text(report["notes"] + "\n", "utf-8")
    (stage / "image.txt").write_text(report["image"] + "\n", "ascii")
    checksums = "".join(f"{digest(path)}  {path.name}\n" for path in sorted(stage.iterdir()))
    (stage / "SHA256SUMS").write_text(checksums, "ascii")


def draft_command(tag, commit, assets):
    return ["gh", "release", "create", tag, "--repo", "github.com/" + REPO,
            "--target", commit, "--draft", "--title", "docketed " + tag[1:],
            "--notes-file", "release-notes.txt", *sorted(assets)]


def draft(tag, commit, output, assets):
    def api(path, *args):
        return subprocess.run(
            ["gh", "api", "--hostname", "github.com", "repos/" + REPO + path, *args],
            capture_output=True, check=True, text=True,
        ).stdout.strip()

    require(api("", "--jq", ".visibility") == "public", "Public distribution requires a public repository")
    require(api("/commits/main", "--jq", ".sha") == commit, "Pushed main changed before upload")
    existing = api("/releases", "--paginate", "--jq", ".[].tag_name").splitlines()
    require(tag not in existing, "A release or draft already uses this tag")
    subprocess.run(draft_command(tag, commit, assets), check=True, cwd=output)


def main():
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    parser.add_argument("tag")
    parser.add_argument("incoming", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument("--draft", action="store_true", help="Also upload to a new GitHub draft")
    args = parser.parse_args()
    incoming = args.incoming.resolve(strict=True)
    output = args.output.absolute()
    require(not output.exists() and not output.is_symlink(), "Choose a new output directory")
    require(not output.resolve().is_relative_to(ROOT) and not incoming.is_relative_to(ROOT),
            "Keep release files outside the source checkout")
    commit = source(args.tag)
    public = pinned_key(args.tag[1:])
    with tempfile.TemporaryDirectory(prefix=".release-", dir=output.parent) as temp:
        key = Path(temp) / "public"
        key.write_bytes(public)
        stage = Path(temp) / "assets"
        stage.mkdir(mode=0o700)
        assemble(incoming, stage, key, args.tag, commit)
        assets = [p.name for p in stage.iterdir()]
        require(source(args.tag) == commit, "Source changed while collecting artifacts")
        require(not output.exists() and not output.is_symlink(), "Output appeared during assembly")
        stage.rename(output)
    print(f"Verified {args.tag} at {commit} in {output}", flush=True)
    if args.draft:
        draft(args.tag, commit, output, assets)


if __name__ == "__main__":
    try:
        main()
    except (Invalid, OSError) as error:
        sys.exit(f"Release refused. {error}")
    except (KeyError, TypeError, ValueError, AttributeError) as error:
        sys.exit(f"Release refused. Malformed input ({type(error).__name__}).")
    except subprocess.CalledProcessError as error:
        sys.exit(f"Release refused. {error.cmd[0]} exited with {error.returncode}.")
