# Assemble a synchronized stable release

`scripts/release/assemble.py` collects already tested desktop installers, updater payloads, standalone servers and a pinned server image reference. It never builds or signs anything. The default invocation reads public Git refs and stages a new local directory. Only a maintainer deliberately adding `--draft` can invoke the GitHub CLI. Publication and promotion to latest remain separate manual actions. This flow uses no GitHub Actions.

**The public release path is gated.** The maintainer must provision and protect the production signing key outside the repository, commit its public half to the desktop configuration and ship a trusted updater-capable build. A checkout missing the key, full platform matrix or stable endpoint cannot produce a verified release. The existing personal Mac script stays separate. Ad hoc Mac builds are unsuitable for this public channel.

## 1. Prepare one build identity

Use Python 3.11 or newer, Git and [minisign](https://jedisct1.github.io/minisign/) with Ed25519 support on the collecting machine. The optional upload also needs an authenticated GitHub CLI on that machine. For a Homebrew setup, install the tools with `brew install python git minisign` and add `gh` only for maintainers making drafts. No desktop client needs these tools or a GitHub login.

- Choose one stable tag such as `v1.2.3`. Synchronize the workspace version, all inherited Rust package versions including `docketed-server`, Cargo.lock, package.json, both npm lockfile version fields and the Tauri version.
- In the committed `src-tauri/tauri.conf.json`, require `bundle.createUpdaterArtifacts` to be `true`. The only supported updater settings are `pubkey` and `endpoints`. Set `plugins.updater.pubkey` to the complete Tauri public key text. Set `plugins.updater.endpoints` to the single anonymous HTTPS feed `https://github.com/jtw-code/docketed/releases/latest/download/latest.json`. Keep the private key and its password out of the checkout, command line and logs. See the [Tauri updater guide](https://v2.tauri.app/plugin/updater/).
- Use a clean checkout of the pushed main commit on every builder. Record the full `git rev-parse HEAD` at build time. Keep that commit at the tip of public main until assembly completes. Leave the proposed tag uncreated. Existing tags and versions at or below any stable remote tag are refused.
- Build and test each native artifact on the corresponding OS and architecture. Confirm installer trust, clean installation, launch, tray behavior, permission prompts, a signed upgrade from the prior supported release, data retention and MCP reconnection. Verify Developer ID signing and notarization for macOS and Authenticode for Windows. For each server binary record its actual `--version` output on the builder. Keep the build reports and original SHA-256 values for comparison.

## 2. Collect the inputs

Use a private staging directory outside the checkout. These canonical names use example version 1.2.3. Rename copies without modifying the signed bytes. Each updater payload can be at most 256 MiB. Place each updater signature beside its payload with `.sig` appended.

| Target | Updater payload | Manual installer | Standalone server |
|---|---|---|---|
| darwin-aarch64 | `docketed-1.2.3-darwin-aarch64.app.tar.gz` | `docketed-1.2.3-darwin-aarch64.dmg` | `docketed-server-1.2.3-darwin-aarch64` |
| windows-x86_64 | `docketed-1.2.3-windows-x86_64-setup.exe` | Same NSIS installer | `docketed-server-1.2.3-windows-x86_64.exe` |
| linux-x86_64 | `docketed-1.2.3-linux-x86_64.AppImage` | `docketed-1.2.3-linux-x86_64.deb` | `docketed-server-1.2.3-linux-x86_64` |

The server image must have a version tag, immutable SHA-256 manifest digest and OCI labels `org.opencontainers.image.version` and `org.opencontainers.image.revision` matching the release. Build `Dockerfile.server` with `--build-arg VERSION=1.2.3 --build-arg REVISION="$(git rev-parse HEAD)"` to populate both labels. Verify the version inside the image too. The assembler accepts a single image manifest. For a multi-architecture index choose a specific platform manifest and identify that platform in the notes. Obtain its unmodified manifest and configuration blobs from the image builder or registry. For an existing image, [Skopeo inspect](https://github.com/containers/skopeo/blob/main/docs/skopeo-inspect.1.md) supports raw output.

```sh
IN=/absolute/path/to/incoming
IMAGE=registry.example/team/docketed-server@sha256:REPLACE_WITH_MANIFEST_DIGEST
skopeo inspect --raw "docker://$IMAGE" > "$IN/image-manifest.json"
skopeo inspect --config --raw "docker://$IMAGE" > "$IN/image-config.json"
```

Both files stay local. The signed report includes the versioned reference and pins the manifest digest. The manifest in turn pins the config digest. The assembler checks those exact bytes and labels. It does not pull layers, check registry availability or run programs from the release.

## 3. Sign the evidence

Prepare `$IN/release.json` as UTF-8 JSON. Replace every placeholder with the recorded values. Use a UTC date including seconds and plain-text public release notes. Set each `verified` field to true **only after** reviewing that target’s checks above. The assembler rejects any false or missing attestation.

```json
{
  "tag": "v1.2.3",
  "commit": "FULL_COMMIT",
  "pub_date": "2026-12-28T21:00:00Z",
  "notes": "Describe the changes, upgrade steps and image architecture.",
  "image": "registry.example/team/docketed-server:1.2.3@sha256:REPLACE_WITH_MANIFEST_DIGEST",
  "platforms": [
    {"target":"darwin-aarch64","version":"1.2.3","commit":"MAC_COMMIT","server_version":"docketed-server 1.2.3","verified":false},
    {"target":"windows-x86_64","version":"1.2.3","commit":"WINDOWS_COMMIT","server_version":"docketed-server 1.2.3","verified":false},
    {"target":"linux-x86_64","version":"1.2.3","commit":"LINUX_COMMIT","server_version":"docketed-server 1.2.3","verified":false}
  ],
  "sha256": {}
}
```

Fill the inventory for all eight binaries and the three Tauri signature files from the repository root. Compare it to the independent builder reports before signing. A mismatched digest is a reason to stop.

```sh
python3 -I -B - "$IN" <<'PY'
import json, pathlib, runpy, sys
directory = pathlib.Path(sys.argv[1])
release = directory / "release.json"
data = json.loads(release.read_text("utf-8"))
tools = runpy.run_path("scripts/release/assemble.py")
assets = dict(tools["artifacts"](data["tag"][1:]))
names = set(assets) | {name + ".sig" for name, target in assets.items() if target}
data["sha256"] = {name: tools["digest"](directory / name) for name in sorted(names)}
release.write_text(json.dumps(data, indent=2) + "\n", "utf-8")
PY
```

After review, use the protected Tauri signing environment and the same key as the updater to sign the exact report bytes with `npm run tauri -- signer sign "$IN/release.json"`. This adds `release.json.sig`. Any change requires renewed review and signing. The assembler accepts the standard Tauri Base64 wrapping of the complete textual minisign public key and signatures. It passes the decoded report and payload signatures to `minisign -V` against the committed key. It also checks a signed version field when present. No public key from the incoming directory is trusted.

## 4. Verify and optionally create a draft

Use fresh output directories outside the checkout. The first command performs verification and local assembly. Run the second only after reviewing the first output and deciding to create a [GitHub release draft](https://cli.github.com/manual/gh_release_create).

```sh
python3 -I -B scripts/release/assemble.py v1.2.3 "$IN" /absolute/path/to/review
python3 -I -B scripts/release/assemble.py v1.2.3 "$IN" /absolute/path/to/staged --draft
```

Both commands verify the source and all inputs afresh. The output contains only the eight binaries, three updater signatures, signed report and signature, `release-notes.txt`, `image.txt`, `latest.json` and `SHA256SUMS`. The manifest embeds each updater signature and an exact-tag HTTPS URL. DMG, Debian packages and standalone servers stay outside the updater feed. The SHA-256 list covers every other public file. The signed report authenticates the native inputs. The generated manifest and checksum list are derived outputs and have no separate signature.

Draft mode checks public visibility, current main and existing releases, then creates one draft targeting the recorded commit. On an upload failure, inspect GitHub for a partial draft. Keep it unpublished. Review and remove any incomplete draft before a fresh attempt. The assembler never updates, publishes or deletes an existing release.

Before publication, compare the downloaded draft bytes to the verified inventory, repeat native install and upgrade checks and confirm the source and tag again. Publish manually only after approval. Verify the anonymous latest endpoint and every exact-tag URL without credentials. For a bad release, stop advertising it and prepare a higher patch version.

## Coverage and limits

`tests/release/run.sh` installs verification tools in a disposable Docker image and runs synthetic tests without networking, host ports, repository credentials or production keys. Its fixture creates a private Git history, a local stand-in for public main and ephemeral minisign key pairs. It checks the upload arguments without invoking GitHub. These tests cannot attest real native architectures, binary version output, platform signing, notarization, usability, upgrade safety or GitHub upload behavior. Those remain maintainer checks.
