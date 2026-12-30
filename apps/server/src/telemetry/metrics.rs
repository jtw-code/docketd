//! Prometheus text exposition with a fixed number of series. No request data
//! can become a label. Copy the counters before formatting or doing any I/O.
use axum::http::{header, StatusCode};
use std::{fmt::Write, sync::Mutex, time::Duration};

const LIMITS: [f64; 8] = [0.001, 0.005, 0.01, 0.05, 0.1, 0.5, 1.0, 5.0];

#[derive(Clone, Copy, Default)]
struct Series {
    count: u64,
    errors: u64,
    buckets: [u64; LIMITS.len()],
    seconds: f64,
}

impl Series {
    fn observe(&mut self, elapsed: Duration, failed: bool) {
        self.count += 1;
        self.errors += u64::from(failed);
        let seconds = elapsed.as_secs_f64();
        self.seconds += seconds;
        for (bucket, limit) in self.buckets.iter_mut().zip(LIMITS) {
            *bucket += u64::from(seconds <= limit);
        }
    }

    fn encode(self, text: &mut String, group: &str, unit: &str) {
        let name = format!("docketed_{group}");
        counter(text, &format!("{name}_{unit}_total"), self.count);
        counter(text, &format!("{name}_errors_total"), self.errors);
        let histogram = format!("{name}_duration_seconds");
        writeln!(text, "# TYPE {histogram} histogram").unwrap();
        for (count, limit) in self.buckets.into_iter().zip(LIMITS) {
            writeln!(text, "{histogram}_bucket{{le=\"{limit}\"}} {count}").unwrap();
        }
        writeln!(text, "{histogram}_bucket{{le=\"+Inf\"}} {}", self.count).unwrap();
        writeln!(text, "{histogram}_count {}", self.count).unwrap();
        writeln!(text, "{histogram}_sum {}", self.seconds).unwrap();
    }
}

fn counter(text: &mut String, name: &str, value: u64) {
    writeln!(text, "# TYPE {name} counter\n{name} {value}").unwrap();
}

#[derive(Clone, Copy, Default)]
struct Metrics {
    http: Series,
    mcp: Series,
    db: Series,
    auth_failures: u64,
    conflicts: u64,
}

static METRICS: std::sync::LazyLock<Mutex<Metrics>> = std::sync::LazyLock::new(Mutex::default);

fn locked() -> std::sync::MutexGuard<'static, Metrics> {
    METRICS.lock().unwrap_or_else(|err| err.into_inner())
}

pub(super) fn http(elapsed: Duration, status: StatusCode) {
    let mut m = locked();
    m.http.observe(
        elapsed,
        status.is_client_error() || status.is_server_error(),
    );
    m.auth_failures += u64::from(status == StatusCode::UNAUTHORIZED);
}

pub(super) fn mcp(elapsed: Duration, failed: bool) {
    locked().mcp.observe(elapsed, failed);
}

pub(super) fn database(elapsed: Duration, failed: bool, conflict: bool) {
    let mut m = locked();
    m.db.observe(elapsed, failed);
    m.conflicts += u64::from(conflict);
}

pub(super) async fn render() -> ([(header::HeaderName, &'static str); 1], String) {
    let snapshot = *locked();
    let mut text = String::with_capacity(3072);
    snapshot.http.encode(&mut text, "http", "requests");
    snapshot.mcp.encode(&mut text, "mcp", "calls");
    snapshot.db.encode(&mut text, "db", "operations");
    counter(
        &mut text,
        "docketed_auth_failures_total",
        snapshot.auth_failures,
    );
    counter(&mut text, "docketed_conflicts_total", snapshot.conflicts);
    // Serve existing dashboards from exactly the same snapshot and bucket boundaries.
    let legacy = text.replace("docketed_", "docketd_");
    text.push_str(&legacy);
    (
        [(
            header::CONTENT_TYPE,
            "text/plain; version=0.0.4; charset=utf-8",
        )],
        text,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn histogram_is_cumulative_and_includes_slow_operations() {
        let mut series = Series::default();
        series.observe(Duration::from_millis(5), false);
        series.observe(Duration::from_secs(20), true);
        let mut body = String::new();
        series.encode(&mut body, "http", "requests");
        assert!(body.contains("docketed_http_requests_total 2\n"));
        assert!(body.contains("docketed_http_errors_total 1\n"));
        assert!(body.contains("docketed_http_duration_seconds_bucket{le=\"0.001\"} 0\n"));
        assert!(body.contains("docketed_http_duration_seconds_bucket{le=\"0.005\"} 1\n"));
        assert!(body.contains("docketed_http_duration_seconds_bucket{le=\"+Inf\"} 2\n"));
        assert!(body.contains("docketed_http_duration_seconds_count 2\n"));
    }
}
