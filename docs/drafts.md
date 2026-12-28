# Local drafts

The desktop keeps one new-ticket draft and separate ticket edits and activity drafts for each ticket. Start typing to save a draft. Select **Drafts** to resume it or discard it after confirmation. Closing an unsaved editor offers to keep the draft. Switching away from an unsent note or review also prompts. Hiding the window in the tray leaves the session running.

Drafts keep Markdown source. The preview uses the normal ticket renderer. Adding a note, submitting an edit or creating a ticket clears the corresponding draft after acknowledgment. A lost response leaves the draft available. Retries of unchanged notes and new tickets reuse their request IDs. Submitting a review note and marking a ticket reviewed are separate actions.

## Concurrent changes

A ticket edit remembers its original revision. If the ticket changes, the editor keeps your text and shows the latest version for comparison. **Keep my edits on the latest revision** carries your changed fields forward, fills untouched fields from the newer ticket and leaves the editor open. Review the result, especially when both writers edited the same field, then explicitly save. The write still checks that revision. A new conflict requires another comparison. A stale review draft asks for confirmation before posting.

## Storage and limitations

The current app uses the `local` workspace. The webview stores a versioned draft list in local storage, separate from ticket data, archives and MCP. It stores changed form fields, the draft type, ticket ID, revision and retry ID. Drafts are plain text on this device. They are neither encrypted nor synced. Do not paste secrets. The store skips drafts containing common credential patterns such as authorization headers or token-bearing links. Pattern checks cannot detect every secret.

An exclamation mark beside **Drafts** indicates that at least one draft is only in memory, including when storage is unavailable or full. Copy that text before quitting. A failed write can leave an older copy on disk. Guarded native smoke sessions never load or save persistent drafts. The Settings quit button checks for drafts. The native tray quit action and forced process exits currently bypass that prompt. Ordinary persisted edits survive a restart.

## Integration points

There is no remote workspace switcher or automatic installer yet. Before a future workspace switch or update, await `guardDraftsBeforeLeaving("workspace")` or `guardDraftsBeforeLeaving("update")` from `ui/app.ts`. A false result cancels the operation. On a successful switch, isolate the new view with a fresh `Drafts` instance using a stable workspace and principal identifier. Never use an access token, credentialed URL or a display name as a workspace ID. Preserve the prior instance in memory if the user intends to return to temporary drafts.

The Docker frontend suite exercises storage isolation, simulated restart, stale edits, retry IDs, workspace and update decisions and unavailable storage. For a native check, use [a disposable GUI VM](testing.md). Type a review, hide the window, reopen it and verify the text. In an isolated non-smoke test profile, repeat across a process restart. Send changes to the same ticket from the VM's second client and verify that a stale save needs explicit comparison. Keep real installations and live projects out of these checks.
