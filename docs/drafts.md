# Local drafts

The desktop keeps one new-ticket draft and separate ticket edits and activity drafts for each ticket. Start typing to save a draft. Select **Drafts** to resume it or discard it after confirmation. Closing an unsaved editor offers to keep the draft. Switching away from an unsent note or review also prompts. Hiding the window in the tray leaves the session running.

Drafts keep Markdown source. The preview uses the normal ticket renderer. Adding a note, submitting an edit or creating a ticket clears the corresponding draft after acknowledgment. A lost response leaves the draft available. Retries of unchanged notes and new tickets reuse their request IDs. Submitting a review note and marking a ticket reviewed are separate actions.

## Concurrent changes

A ticket edit remembers its original revision. If the ticket changes, the editor keeps your text and shows the latest version for comparison. **Keep my edits on the latest revision** carries your changed fields forward, fills untouched fields from the newer ticket and leaves the editor open. Review the result, especially when both writers edited the same field, then explicitly save. The write still checks that revision. A new conflict requires another comparison. A stale review draft asks for confirmation before posting.

## Storage and limitations

Local drafts use the `local` workspace. Remote drafts are keyed by the connection ID and authenticated principal ID. The webview stores a versioned draft list in local storage, separate from ticket data, archives and MCP. It stores changed form fields, the draft type, ticket ID, revision and retry ID. Drafts are plain text on this device. They are neither encrypted nor synced. Do not paste secrets. The store skips drafts containing common credential patterns such as authorization headers or token-bearing links. Pattern checks cannot detect every secret.

An exclamation mark beside **Drafts** indicates that at least one draft is only in memory, including when storage is unavailable or full. Copy that text before quitting. A failed write can leave an older copy on disk. Guarded native smoke sessions never load or save persistent drafts. Settings, the tray quit action and ordinary OS quit requests check for drafts in all open workspaces. The app also warns about in-memory dashboard edits and refuses to quit while desktop writes are pending. Forced termination can bypass this prompt. Persisted ticket edits survive a restart.

## Integration points

Switching workspaces checks for drafts and preserves each workspace’s in-memory store. The desktop asks before leaving the current workspace and before quitting. On updater-enabled builds, **Install and restart** checks for drafts across workspaces. Cancel to keep editing. The desktop blocks installation while a write is pending and prevents new desktop writes during the download and installation.

The Docker frontend suite exercises storage isolation, simulated restart, stale edits, retry IDs, workspace and update decisions and unavailable storage. The Chromium test uses simulated tray events and a full page reload to check recovery and cancellation. For a native check, use [a disposable GUI VM](testing.md). Type a review, hide the window, reopen it and verify the text. In an isolated non-smoke test profile, repeat across a process restart. Send changes to the same ticket from the VM's second client and verify that a stale save needs explicit comparison. Keep real installations and live projects out of these checks.
