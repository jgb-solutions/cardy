//! Internal HTTP (Axum): `/healthz` and `/metrics`. Bound to its own port,
//! which is never exposed publicly.
//!
//! `/healthz` answers 200 `ok` while the process serves. When a folder Speed
//! writes to failed its last probe ([`Health`]) it still answers 200, with
//! `degraded` and the folders in the body: social cards keep working, so
//! Docker must not count the container as down for it (and Litestream, which
//! waits for a healthy Speed, must still start). The alert on
//! `speed_disk_writable` is what pages.

use axum::{Router, routing::get};
use metrics_exporter_prometheus::PrometheusHandle;

use crate::health::Health;

pub fn router(metrics: PrometheusHandle, health: Health) -> Router {
    // When this process started (Prometheus' usual name): the restart alert
    // counts its changes.
    let started = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs_f64();
    metrics::gauge!("process_start_time_seconds").set(started);
    Router::new()
        .route(
            "/healthz",
            get(move || {
                std::future::ready(match health.report() {
                    Ok(ok) => ok,
                    Err(degraded) => degraded,
                })
            }),
        )
        .route(
            "/metrics",
            get(move || {
                process::collect();
                std::future::ready(metrics.render())
            }),
        )
}

/// CPU seconds and resident memory, read from `/proc/self` on each scrape,
/// under the names Prometheus' own clients use. Linux only (production);
/// elsewhere the series are simply absent.
mod process {
    #[cfg(target_os = "linux")]
    pub fn collect() {
        // utime and stime are fields 14 and 15 of /proc/self/stat, in clock
        // ticks; USER_HZ is fixed at 100 in the Linux user ABI. Fields are
        // counted after the ")" that closes the command name.
        if let Ok(stat) = std::fs::read_to_string("/proc/self/stat")
            && let Some((_, rest)) = stat.rsplit_once(')')
        {
            let f: Vec<&str> = rest.split_whitespace().collect();
            let ticks = |i: usize| f.get(i).and_then(|v| v.parse::<f64>().ok());
            if let (Some(user), Some(system)) = (ticks(11), ticks(12)) {
                metrics::gauge!("process_cpu_seconds_total").set((user + system) / 100.0);
            }
        }
        if let Ok(status) = std::fs::read_to_string("/proc/self/status")
            && let Some(kb) = status
                .lines()
                .find_map(|l| l.strip_prefix("VmRSS:"))
                .and_then(|v| v.trim().trim_end_matches("kB").trim().parse::<f64>().ok())
        {
            metrics::gauge!("process_resident_memory_bytes").set(kb * 1024.0);
        }
    }

    #[cfg(not(target_os = "linux"))]
    pub fn collect() {}
}
