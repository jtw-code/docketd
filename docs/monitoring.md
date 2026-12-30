# Server monitoring

The server also emits the previous `docketd_*` metric names for existing dashboards. Use one prefix per query to avoid counting each sample twice.

## Management listener

Set `management_bind` in the server's [TOML configuration](server.md) or pass `--management-bind`. Omit it to disable management endpoints.

```toml
management_bind = "127.0.0.1:9091"
log_level = "info"
log_format = "json"
```

Management uses its own plain HTTP socket without authentication. Use loopback for a local collector. In containers, bind to `0.0.0.0:9091` on a private network accessible only to trusted monitoring services. Keep that port unpublished and outside the public reverse proxy.

| GET path | Expected response |
| --- | --- |
| `/health` | HTTP 200 when the management listener can respond. No database access. |
| `/ready` | HTTP 200 after a real read of ticket storage. HTTP 503 on failure, a one-second timeout or an outstanding probe. |
| `/metrics` | HTTP 200 with Prometheus text exposition. Available even during a storage outage. |

Use health for a process liveness probe. Use readiness to determine when to send application traffic. A timeout leaves at most one storage probe running. The listener never returns counts or error details from the readiness query.

## Logs

Set `log_format` to `text` or `json`. The corresponding CLI options are `--log-format` and `--log-level`. Levels are `off`, `error`, `warn`, `info`, `debug` and `trace`. Use `info` for successful requests and MCP tool outcomes. Normal server telemetry goes to stdout.

The server generates a fresh correlation ID for each application HTTP request. Match its `X-Request-ID` response header to the `request_id` field of `http_request` and `mcp_tool` events. HTTP events include a fixed route class, numeric status, outcome and duration in milliseconds. Streaming requests measure time to the response headers. Tool events time execution separately because an HTTP 200 can carry an MCP error.

A named actor's internal ID may appear after authentication. Treat logs as sensitive. The telemetry layer omits bearer and credential values, headers, raw paths, query strings, client-supplied correlation IDs, request and response bodies, ticket content and error messages. Only server telemetry events are enabled, even at trace level.

## Prometheus

A minimal scrape job for a collector on the same host is shown below.

```yaml
scrape_configs:
  - job_name: docketed
    scrape_interval: 15s
    static_configs:
      - targets: ["127.0.0.1:9091"]
```

Metrics are process totals and reset at restart. Series have fixed names. Only histogram bucket boundaries add labels. Prometheus attaches the configured job and instance at scrape time.

| Counter | Meaning |
| --- | --- |
| `docketed_http_requests_total` | Application HTTP requests, including the MCP transport |
| `docketed_http_errors_total` | HTTP 4xx and 5xx responses |
| `docketed_mcp_calls_total` | Dispatched MCP tool calls |
| `docketed_mcp_errors_total` | Failed tool calls |
| `docketed_db_operations_total` | Repository calls, including authentication and readiness |
| `docketed_db_errors_total` | Failed repository calls, including rejected requests and revision conflicts |
| `docketed_auth_failures_total` | HTTP 401 responses |
| `docketed_conflicts_total` | Revision conflicts reported at the storage boundary |

The histograms `docketed_http_duration_seconds`, `docketed_mcp_duration_seconds` and `docketed_db_duration_seconds` expose cumulative `_bucket`, `_sum` and `_count` samples. Finite buckets end at 1, 5, 10, 50, 100 and 500 ms, then 1 and 5 seconds. Database durations include time waiting for the repository lock.

Use this PromQL query for the 95th percentile HTTP response time per instance over five minutes.

```promql
histogram_quantile(0.95, sum by (instance, le) (rate(docketed_http_duration_seconds_bucket[5m])))
```

## Isolated verification

Run `tests/monitoring/run.sh` with Docker Compose and the locked JavaScript dependencies installed. The runner starts a disposable server, a client and Prometheus without publishing ports. It checks authenticated HTTP and MCP requests, a revision conflict, a failed authentication, a temporary storage failure and recovery, a real Prometheus query, and log redaction and correlation. The client temporarily renames a table in its private test volume. The runner removes the test project and volumes on exit.

See the [optional Grafana dashboard](grafana.md) for an importable example and tested Prometheus queries.
