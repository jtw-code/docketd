# Docketed Query Language (DQL)

Use DQL in advanced search or pass a `dql` string to the MCP tool `search_tickets`. Each query returns tickets. Replace `APP` with your project prefix.

## Examples

| Goal | DQL |
| --- | --- |
| Review a release | `project = APP AND target_version = 1.0.0 ORDER BY priority DESC, id` |
| Compare upcoming versions | `target_version >= 1.0.0 AND target_version < 2.0.0 ORDER BY target_version, id` |
| Find unscheduled tickets | `target_version IS EMPTY` |
| Triage blocked work | `status = Blocked AND priority IN (High, Urgent) ORDER BY updated` |
| Find stale work | `status != Done AND updated < -7d ORDER BY updated ASC` |
| Find missing closing commits | `status = Done AND commit IS EMPTY` |
| Find work assigned to me or my agents | `assignee IN (currentUser(), myAgents()) AND status != Done` |
| Find tickets another person’s agents contributed to | `contributor = agentsOf('Ava Lee')` |
| Find research written by my agents | `note.kind = research AND note.author = myAgents()` |
| Review this week’s updated tickets with research notes | `note.kind = research AND updated >= startOfWeek() ORDER BY updated DESC` |
| Combine text and labels | `(text ~ "token proxy" OR label = auth) AND status NOT IN (Done, "In review")` |
| Find tickets with source links | `note.url IS NOT EMPTY` |

### MCP

Use `validate_query` to check syntax and types without running a search. The same parser validates `search_tickets`.

```js
validate_query({"dql": "priority >= High AND updated < -7d"})
// {"valid":true}

validate_query({"dql": "status = Unknown"})
// {"valid":false,"error":"Expected one of Backlog, In progress, Blocked, In review, Done","start":9,"end":16}

search_tickets({
  "project": "APP",
  "open_only": true,
  "dql": "priority >= High AND updated < -7d ORDER BY updated ASC",
  "limit": 25,
  "offset": 0
})
```

An error covers UTF-8 bytes from `start` inclusive to `end` exclusive in the decoded query. Equal offsets at the end indicate a missing token. Validation resolves identity references against the user directory. It does not check whether matching tickets or project prefixes exist.

Simple filters, the ordinary `query` search and the DQL expression must **all** match. The `match_any` option affects the ordinary `query` only. DQL `ORDER BY` overrides `sort` and `direction`. Filtering and ordering precede pagination, with up to 100 tickets per page. Omit `dql` to use simple search alone.

## Syntax

- Write a predicate as `field operator value`. Combine predicates with `NOT`, `AND` and `OR`, in that order of precedence. Parentheses override precedence.
- Use `=`, `!=`, `IN (a, b)`, `NOT IN (a, b)`, `IS EMPTY` or `IS NOT EMPTY` on all fields except the special fields `text` and `commit` described below.
- Ordered comparisons use `<`, `<=`, `>` and `>=`. Text matching uses `~` and its inverse `!~`. The table lists which fields accept these operators.
- Keywords, fields, functions and enumerated values ignore ASCII case. Bare values accept letters, numbers and `_ - . : +`. Quote values containing whitespace or special characters with single or double quotes. Escape quotes and backslashes with a backslash, as in `title = 'It\'s ready'`. Use `IS EMPTY` for missing values. Empty or whitespace-only literals are invalid.
- Append `ORDER BY` with comma-separated keys, each optionally followed by `ASC` (default) or `DESC`. A query may consist of just `ORDER BY` and its keys.

## Fields

| Field | Values | Additional comparisons | Sortable |
| --- | --- | --- | --- |
| `id` | Ticket ID such as `APP-42`, sorted by prefix then number | Text match | Yes |
| `project` | Prefix of 1–12 ASCII letters | | Yes |
| `title` | Ticket title | Text match | Yes |
| `description` | Ticket body | Text match | |
| `status` | `Backlog`, `"In progress"`, `Blocked`, `"In review"`, `Done` in workflow order | | Yes |
| `priority` | `Low`, `Normal`, `High`, `Urgent` in ascending order | Ordered | Yes |
| `label` or `labels` | Individual label | Text match | |
| `target_version` | Semantic version, optional leading `v`, e.g. `v1.2.0-rc.1` | Ordered | Yes |
| `created`, `updated` | UTC instant | Ordered | Yes |
| `revision` | Nonnegative integer | Ordered | Yes |
| `creator` | Identity that created the ticket | | |
| `assignee` | Currently assigned identity | | |
| `contributor` | Identity recorded in ticket activity or notes | | |
| `note.kind` | `work`, `research`, `review`, `status`, `link`, `assignment` | | |
| `note.author` | Identity or the origin category `human` or `agent` | | |
| `note.text` | Activity text | Text match | |
| `note.created` | UTC instant | Ordered | |
| `note.url` | Individual source URL | Text match | |
| `text` | ID, title, description, labels and activity text | **Only** `~`, `!~` | |
| `commit` | Current closing commit | **Only** `IS EMPTY`, `IS NOT EMPTY` | |

Versions use numeric components, with prereleases before the corresponding release and build metadata breaking ties. Unscheduled tickets sort last in either direction. SQLite resolves remaining sort ties by most recent update, then descending row ID.

`commit IS NOT EMPTY` follows the `closing_commit` in `get_ticket`. The ticket must be Done and its latest status entry must have a commit. A reopened ticket or a ticket closed again without a commit will match `commit IS EMPTY`. The simple `has_commit` filter includes historical commits.

### People and agents

Use a stable identity ID or an unambiguous display name with `creator`, `assignee`, `contributor` and `note.author`. IDs match exactly and take precedence over names. Display names ignore ASCII case. Two agents named Codex require IDs to distinguish them, even if they have different owners or instance labels. Explicit references include inactive identities so historical work remains searchable. Prefer IDs in saved queries that need to survive display name changes.

On `note.author` the values `human` and `agent` always select an origin category, including on legacy notes. Use the identity’s ID to select a person or agent whose name matches a category.

- `currentUser()` selects the active human owner, including when one of that person’s agents is calling.
- `myAgents()` selects that owner’s active agents. It excludes the owner.
- `agentsOf('Ava Lee')` selects an identified human’s active agents. The argument accepts a name or ID. An inactive owner has no active agents.

These functions work with `=`, `!=`, `IN` and `NOT IN`. For a group, equality means membership. An empty group matches no tickets with `=` and all tickets with `!=`. Lists can mix literals and functions, and groups expand when the query runs.

### Matching text and collections

Equality on titles, descriptions, labels, activity text and URLs ignores ASCII case. For `id`, `label` and `note.url`, `~` looks for a literal substring, ignoring ASCII case.

For `text`, `title`, `description` and `note.text`, `~` uses the full-text search indexes. Words match by prefix and terms of at least three characters can also match inside words. All terms must match. Use `title ~ "auth*"` to require a word prefix. To search an exact phrase, preserve the inner double quotes as in `description ~ '"release build"'`.

Generated link and unlink messages are excluded from text searches and excerpts to protect cross-project ticket IDs. Use `note.kind = link` to find tickets with link activity. Use `note.url IS NOT EMPTY` to find notes with source URLs. These filters answer different questions.

Each positive label predicate requires at least one matching label. Positive note conditions apply to the **same note**. For example, `note.kind = research AND note.author = human AND note.text ~ "proxy token"` requires one human research note matching both terms. Grouping with parentheses preserves this rule. Negative note comparisons test absence across the ticket. Use `NOT (note.kind = research AND note.author = human)` to exclude tickets with any human research note.

Negative predicates include missing values. For example, `label != security` requires that no label equals `security`, and it includes unlabeled tickets. To require a scheduled version other than 1.0.0, use `target_version IS NOT EMPTY AND target_version != 1.0.0`.

## Dates and time

Every execution takes one clock reading for all date expressions. Saved queries should retain the DQL string so the next execution gets a fresh reading. All calculations use **UTC** and millisecond precision. Sub-millisecond digits are truncated.

- `now()` is that reading. `startOfWeek()` is Monday at 00:00 UTC. `startOfMonth()` is the first of the month at 00:00 UTC. Each function takes no arguments.
- A signed integer and lowercase unit specify a duration from the same reading. Use `-24h`, `-7d`, `-4w` or a positive value like `+1d`. A day is 24 hours and a week is seven days, independent of daylight saving.
- A date such as `2024-02-29` represents exactly midnight at the start of that UTC day. RFC 3339 timestamps require a time zone, e.g. `2024-03-01T01:00:00+02:00` equals `2024-02-29T23:00:00Z`.
- To include all of February 29, use `created >= 2024-02-29 AND created < 2024-03-01`. An equality test matches only the instant given. The simple `updated_from` and `updated_to` filters retain their inclusive calendar-day semantics.

## Limits

Each query accepts up to 4,096 UTF-8 bytes, 256 tokens, 32 predicates, 12 combined levels of grouping and unary `NOT`, 50 input values per list, 4,096 identity values after group expansion and five distinct sort keys. A `~` or `!~` value can contain up to 512 UTF-8 bytes. Null characters are invalid. SQLite can interrupt expensive searches, in which case adding a project or narrowing search terms may help.

## Counts and groups

`aggregate_tickets` accepts a `search` object with the same project restrictions, filters, text and DQL as `search_tickets`. Results include every matching ticket once. Limit, offset and sorting have no effect. Omit `group_by` for a single total (including zero). To count open work by assignee, call it with the following arguments.

```json
{"search":{"dql":"status != Done"},"group_by":"assignee"}
```

Each entry in `items` contains `key` and `count`. Identity groups use stable IDs and keep missing values under a null key. Dates use the UTC creation date, weeks begin on Monday and month keys are YYYY-MM. Group choices are project, status, priority, creator, assignee, day, week and month.
