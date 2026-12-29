# Release readiness

## v0.1.2 for Apple Silicon

This private Mac release uses an ad hoc signature and manual DMG updates. It has no Apple notarization or production updater key. The release tag identifies the exact source even if an earlier local build displayed the same version number.

- Create projects from the toolbar, the ticket editor or MCP. New installations start with no projects.
- Use dark mode, Markdown preview, target versions, reciprocal ticket links, and dedicated links for GitHub commits, branches and pull requests.
- Search partial words or write DQL queries, save views and build dashboards. A stale edit shows an error and leaves the editor open so you can copy your changes before retrying.
- Local MCP stays on `http://127.0.0.1:47831/mcp` with no credentials. For remote work, configure an authenticated server and give each person and each owned agent separate credentials. A desktop can keep both local and remote workspaces. [Review the tool contract and client settings](mcp.md).
- Before installing, export each local database and [back up each server](backup.md). Keep a stopped copy of the old data directory and the old installer. SQLite upgrades to schema 16, and new exports use JSON version 11. The previous binary may be unable to read either. Review [compatibility](compatibility.md) and [recovery](recovery.md). Local credentials need separate handling.

## Before making the repository public

A read-only review on 2026-12-28 found a private repository with Actions disabled. The old workflow ran on pushes and referenced Apple signing secrets on tagged Mac builds. It was removed at `b95d941`. Keep it disabled. Five prior runs were listed with no retained Actions artifacts. Two runs returned six log files each and three returned empty archives. A pattern scan of the available log files found no likely private keys, access tokens or credential-bearing URLs.

A scan of reachable Git history through `30f9e43` covered 45 commits and 636 file blobs. Matches for embedded HTTP credentials were negative tests with synthetic URLs. This limited screen cannot clear private identifiers, binary contents, deleted refs, unreturned logs or all possible credential formats. Before changing visibility, review the final history, release notes and binary contents, confirm the rights to distribute dependencies and branding, and revoke any exposed credentials. Keep secrets out of source, logs, generated reports and release assets.

| Existing Mac release | Asset size | Required disposition |
| --- | ---: | --- |
| `mac-v0.1.0` | 6,014,351 bytes | Retire the installer. Its updater calls an authenticated GitHub CLI. No further releases should use the `mac-v` prefix. |
| `v0.1.1` | 4,084,615 bytes | Retain a private recovery copy. Review or retire the personal ad hoc installer before public distribution. |

GitHub SHA-256 metadata matched both local build copies. This establishes which files to review. It does not establish trust. Preserve an authorized offline recovery copy and remove obsolete release assets only after maintainer review. Check the resulting asset list and visibility before announcing downloads.

## Signing and bootstrap

1. A designated release owner generates a password-protected Tauri key on a trusted signing machine using the [Tauri signing instructions](https://v2.tauri.app/plugin/updater/). Choose a location outside the checkout and build directories. Keep the passphrase separate. Store an encrypted offline backup under restricted access, then test a restore by signing disposable content and checking it with the intended public key. Only the public key belongs in the app configuration.
2. Follow [release assembly](release-assembly.md) to pin the endpoint and key, synchronize versions and produce signatures. Keep Apple Developer ID and notarization credentials, Windows Authenticode signing access and registry credentials on the respective release machines. No customer GitHub credential is needed.
3. Distribute the trusted bootstrap via a manual installer. Verify the public feed and all versioned downloads from a clean machine with no GitHub account or stored credentials. Use a subsequent signed patch to test the entire Settings flow. A private repository cannot provide this channel.
4. For key rotation, ship a verified transition build using the existing trusted key with the new public key embedded. Keep a verified manual installer for clients that miss the transition. If the old key is lost and cannot be restored, distribute a fresh trusted installer manually. If compromise is suspected, stop the channel, invalidate access, notify affected users through a trusted channel and require a newly trusted installer.

The Rust updater accepts the supported release bundle types only. It refuses debug builds. It requests the stable feed on demand, verifies the exact tag URL and signed report, shows authenticated notes and checks the SHA-256 digest and package signature before installation. The report and signature downloads have size limits of 64 KiB and 8 KiB. The package limit is 256 MiB. The Tauri feed request has a timeout but lacks an explicit response-size limit. Network access requires direct HTTPS to GitHub and its release asset hosts. Downloads ignore system proxy settings. Changes to the MCP proxy cannot route or authorize desktop updates.

## Native verification

Use clean snapshots with synthetic data and no personal OS account or GitHub session. Record the full commit, artifact checksum, OS, architecture, signing result, install size, launch time and idle measurements. Repeat with a previous installation and verify project IDs, ticket bodies, versions, links, research URLs, saved views, assignments, receipts, search and startup preference. Exercise no tray, tray reopen, quit, port conflict and a fresh MCP session on the original address.

| Target | Installation and outstanding checks |
| --- | --- |
| Apple Silicon macOS | Validate the Developer ID signature, notarization and Gatekeeper acceptance of the DMG and app. Drag to Applications, eject the volume and launch the installed copy. Verify menu bar, Dock visibility, launch at login, keychain prompts and signed app archive upgrade. |
| Windows 11 x64 | Build with MSVC and sign the per-user NSIS installer with Authenticode. Verify the publisher and WebView2 download bootstrap on a normal account. Check launch, tray, login registration, credential store, upgrade, uninstall and retention. Successful NSIS launch exits the original app before the user completes the installer. Verify the version after relaunch. |
| Ubuntu 22.04 x64 | Build with WebKitGTK 4.1, Ayatana AppIndicator, librsvg, patchelf and FUSE 2 support. Install the verified local Debian file with `sudo apt install ./package.deb` using its actual filename. Use the package manager for later Debian upgrades. Separately mark the verified AppImage executable and launch it from a writable directory on a FUSE-enabled system. Test its signed replacement and restart. Check launcher and quit with and without tray support. |

## Exercise a bad update

Start with **Later** and cancellation while downloading. Repeat with networking disabled, no target, a malformed manifest, mismatched keys, altered metadata, corrupted payload and a truncated download. The old app must remain usable with its version and data intact. With a valid update, hold a pending write and verify that installation waits. Confirm an install only after writes finish. Reconnect desktop and MCP clients after restart and inspect the saved data.

For a faulty release, withdraw its latest designation and stop advertising its assets. Check what the anonymous latest URL actually returns. Keep affected systems offline from the update channel if necessary. Preserve backups, logs and package hashes. Prepare a higher patch version from corrected source, sign and verify all platforms again, then promote it after approval. Never replace bytes under a used tag or force an application downgrade over migrated data.

For manual recovery, quit fully and preserve the whole data directory. Reinstall a trusted compatible DMG, NSIS installer, AppImage or Debian package for the affected platform. If the older binary cannot read the database, restore its matching pre-upgrade backup into an empty profile. For a server, pause writers, pin the verified image digest and follow [server recovery](backup.md). Recheck grants and credentials before reopening the network.

## Development evidence

The [Docker suites](testing.md) cover anonymous and shared access, named agents, proxy and OIDC routes, backup, restore and server replacement. [Load results](load.md) include search and dashboard timing during concurrent writes. Desktop tests with simulated responses check cancellation, pending writes and failures. The Rust tests consume a signed fixture from the release assembler, with only disposable public keys retained. These checks leave the native installation, credential store, update and rollback tests above open.

### Apple Silicon packaging sample

The local verification build from `238fed680e08795cb76a09d2002e270e38e5a3bd` passed the bundle version check, ad hoc signature verification and `hdiutil verify`. The executable was 14,663,040 bytes. The app occupied 14,380 KiB on disk and the compressed DMG was 6,104,257 bytes. SHA-256 for this specific DMG was `81e558c1c4ee604468da141863ba3207e32ef879f01031bc78c334c2c4a17f6d`. This package has no notarization or installation test and must stay private.

### Linux development sample

A clean `tests/linux/run.sh` run at `238fed6` used Linux ARM64 in Docker with Xvfb and software rendering. The unoptimized executable was 70,133,048 bytes. The first start took 913 ms and two restarts took 530 and 315 ms to reach both webview and MCP readiness, sampled every 100 ms. Each CPU sample covered about ten seconds with the window hidden, after a two-second settling period.

| State | Main RSS | Main CPU | Process tree RSS | Process tree CPU |
| --- | ---: | ---: | ---: | ---: |
| No client | 175,384 KiB | 0.0% | 373,316 KiB | 0.3% |
| MCP connected | 177,380 KiB | 0.2% | 374,760 KiB | 0.2% |

Tree RSS sums the main process and its WebKit descendants and can count shared pages more than once. CPU uses one logical core as 100%. Treat short idle measurements as samples, including scheduler and sampling noise. Compare three or more runs on the same architecture, build profile and runtime with similar host load before attributing a change. The desktop requires zero local ticket-list refreshes while hidden and one catch-up read on reopen in the 50-event browser test. The server has separate [load budgets](load.md). Release package sizes and resource baselines still need native measurements for each supported target.

The Linux webview passed the review, Markdown, search, filtering, reciprocal links, header and inline project creation, hidden startup, reconnect, tray hide and reopen and port collision checks. The harness has no desktop panel or accessibility bus. Its app-indicator and D-Bus warnings need comparison with real desktops. It cannot validate the Linux x64 packages, macOS Dock and login items or the Windows launcher.
