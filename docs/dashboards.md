# Dashboards

Choose a workspace and open **Dashboards** beside **Views**. A dashboard belongs to one workspace. Its searches run there using the current viewer’s access. The desktop never sends a dashboard or its searches to other workspaces.

## Build a dashboard

1. Choose **New dashboard** and enter a unique name. Select one or two columns.
2. Give the first widget a title, choose a display and select its source. **Custom search** combines project, plain text and an optional [DQL](dql.md) expression. For example, use `status = Blocked AND updated < -7d` to find stalled tickets. A project-scoped connection requires an explicit project for custom searches. Choose a saved view for the full filter set or to reuse a search in several widgets.
3. For a chart, group by project, status, priority or assignee. Use **Add widget**, **Move up**, **Move down** and **Remove** to change the layout. A dashboard has 1–24 widgets. Names and widget titles accept 1–100 UTF-8 bytes after trimming.
4. Choose **Save dashboard**. **Edit** reopens your dashboard. Deleting a dashboard removes it for all its viewers and keeps its tickets and saved views.

## Read and drill down

- **Count** shows the total across all pages. Select it to list matching tickets.
- **Table** shows ten tickets at a time, with status and update time. Use **Previous** or **Next** to change pages. Select a ticket to leave the dashboard and open it in this workspace.
- **Bar** and **pie** charts have a keyboard-accessible list of labels and counts. Select a label to list the matching tickets with the widget’s original filters and the selected group. For example, **Unassigned** filters to tickets without an assignee. Choose **Back to widget** to restore the chart.

Each successful widget shows its last refresh time. Times are displayed in your local timezone. DQL date boundaries use UTC. **Refresh** and workspace change events fetch current permissions, dashboards and saved views. Counts, pages and drill-downs are separate live queries. Concurrent edits or a moving date window can change results between them. An empty result shows zero or a no-matches message. An inaccessible view shows an unavailable message and runs no search.

## Sharing and edits

On a remote workspace, a person with write access across all projects can select other people as read-only recipients. Clearing a recipient and saving removes the share. A dashboard shares its layout and custom filters, which may contain sensitive text. It grants no access to projects, tickets or referenced saved views. Share a referenced view separately if recipients need it. A change to that view affects every widget using it. Functions such as `currentUser()` are evaluated for the viewer.

An unsaved edit stays in memory while its dialog is open. A disconnect hides results and the editor. Reconnect with the same account and permissions to resume. If another editor advances the revision, your draft becomes a private copy with a new name. Review the copy and save it or discard it to return to the latest dashboard. The app asks before discarding edits on close. Quitting the app loses unsaved dashboard edits.

Run `tests/dashboard-ui/run.sh` for isolated Docker DOM tests with simulated workspaces and permission changes.
