# Optional Grafana dashboard

[Download the docketed dashboard JSON](../deploy/monitoring/docketed.json) and use it with an existing Prometheus data source. The server runs independently of both Prometheus and Grafana. The dashboard requires no additional Grafana plugins.

## Connect Prometheus

Enable the separate management listener in the [server configuration](server.md). A local Prometheus process on the same machine can scrape a loopback address.

```toml
management_bind = "127.0.0.1:9091"
```

Add a job to the existing Prometheus `scrape_configs` list and reload Prometheus. Adapt the address if the scraper runs elsewhere. See the [Prometheus configuration reference](https://prometheus.io/docs/prometheus/latest/configuration/configuration/#scrape_config).

```yaml
scrape_configs:
  - job_name: docketed
    scrape_interval: 15s
    metrics_path: /metrics
    static_configs:
      - targets: ["127.0.0.1:9091"]
```

**Keep the management listener private.** Its HTTP endpoints are independent of MCP authentication and application TLS. In separate containers, bind the management listener to an address on a dedicated internal network, point Prometheus at the server’s internal hostname and port, and restrict network access to monitoring services. Avoid publishing the management port or forwarding it through the client-facing reverse proxy. Grafana needs access to Prometheus only.

## Import and select instances

1. Confirm that `up{job="docketed"}` returns 1 for each target in Prometheus. Check the management address, firewall and scrape path if the target is down.
2. In Grafana, configure a Prometheus data source whose scrape interval matches the job. The dashboard uses [Grafana’s rate interval](https://grafana.com/docs/grafana/latest/datasources/prometheus/template-variables/#use-__rate_interval) for counter and histogram queries.
3. Use [Grafana’s dashboard import](https://grafana.com/docs/grafana/latest/visualizations/dashboards/build-dashboards/import-dashboards/) to upload `deploy/monitoring/docketed.json`. The dashboard UID is `docketed-server`. Use a different UID on import if you want to keep another copy.
4. Select the **Prometheus** data source at the top of the dashboard. Use **Instance** to select one scrape target, several targets, or all targets. The dashboard reads Prometheus’s `instance` label and has no hard-coded target or data source UID.

## Read the panels

The first row summarizes current rates and estimated HTTP p95 latency. The time series below show how those values change.

| Panels | Interpretation |
| --- | --- |
| Traffic | HTTP requests and MCP tool calls per second. These can overlap because MCP requests travel over HTTP. |
| Latency · p95 | Estimated 95th percentile for HTTP, MCP and storage operations. Bucket counts are summed across the selected instances before computing the percentile. |
| Failures and conflicts | HTTP errors, MCP errors and optimistic concurrency conflicts per second. One operation can contribute to multiple series. |
| Authentication failures | Failed authentication attempts per second. The metric carries no username or token label. |
| Database activity and latency | Operation and error rates, mean operation time and p95. Check `/ready` separately to confirm the server can access its database. |

Rates need at least two scrapes. Idle intervals may have no latency values. A missing series can also indicate a failed scrape, so check the target’s `up` metric before interpreting a gap. Percentiles are estimates from histogram buckets. See [Prometheus histogram quantiles](https://prometheus.io/docs/prometheus/latest/querying/functions/#histogram_quantile).

## Test the integration

After `npm ci`, run `tests/grafana/run.sh` with Docker Compose available. The script creates a disposable project with no published ports. It starts docketed alone, checks `/health`, `/ready` and `/metrics`, then starts Prometheus and Grafana on the internal test network. A synthetic workload exercises authenticated HTTP and MCP calls, errors, conflicts and database operations.

The test reads the provisioned dashboard from Grafana, expands its variables for the test instance and queries every panel through Grafana’s Prometheus data source. It requires a positive observation for each query. The fixture uses anonymous Viewer access solely inside that temporary network. The script removes the containers, network and data volumes on exit.
