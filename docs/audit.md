# Security audit

The standalone server writes an installation-local audit history to SQLite. It remains available when operational logging is disabled. Access requires an authenticated, unrestricted human administrator. Agents, scoped credentials and anonymous clients cannot query or export it. Protect the database and journals with operating-system permissions. Anyone with write access to those files can modify the history.

## Search and export

Send a JSON request to [POST /api/v1/auth](api.md) with the administrator credential.

```json
{
  "action": "search_audit",
  "filter": { "resource": "API-42", "outcome": "denied", "limit": 50 }
}
```

Every filter is optional. Supply an exact `action`, `identity` (actor or human owner ID), `resource` or `outcome`. The time range uses Unix seconds, inclusive `since` and exclusive `until`. Pages have 1–500 records, default 100. The result includes `items`, `retention_days` and `next_before`. Copy a non-null cursor to `filter.before` for the next page, keeping the other filters unchanged. Results run from newest to oldest by increasing event ID read in reverse order.

Use `export_audit` with the same filter and pagination to export the records as JSON. Preserve IDs and request IDs when combining pages. New activity, including the export itself, has higher IDs and stays out of subsequent pages. Expired records may disappear during a long export. Save exported records to protected storage and manage those copies separately.

## Records and retention

Each event has an ID, UTC timestamp in Unix seconds, server-generated `request_id`, action, outcome and optional resource, actor, human owner and public credential IDs. Use the request ID to correlate a result with the HTTP `x-request-id` header and [operational logs](monitoring.md). A failed credential check is recorded without attributing the attempt to a user. Missing credentials, expired sessions and revoked tokens all produce a denial. Host, origin and proxy checks happen before authentication. Use the operational logs for those rejections and malformed transport requests.

Credential, session, identity, permission, ticket and administrative actions use the API operation or action name. Mutations record success in the same transaction as the change. A failed management action rolls back its changes and commits its outcome separately from those changes. Outcomes include `ok`, `denied`, `error`, `conflict`, `unchanged` and `replayed`. The server excludes ticket text, raw arguments, credentials, their digests, URLs and error messages.

Local operator enrollment, export and restore have no network caller. The export event records snapshot creation before filesystem publication. The destination of a successful restore starts its own history. The portable ticket archive excludes this security history, server grants and credentials. Retain the original database securely if these records are required for investigation.

The default retention period is 90 days. An administrator can change it with `{"action":"set_audit_retention","days":180}` for any whole number of days from 1 to 3650. Reducing retention immediately deletes older rows. Search and export omit expired entries, and the next event after the hourly cleanup deadline prunes them physically. An idle server can retain expired rows until activity resumes. The server records policy changes, searches and exports.

Run `bash tests/audit/run.sh` in Docker to check authorization, identity, redaction, cursor behavior and restart persistence.
