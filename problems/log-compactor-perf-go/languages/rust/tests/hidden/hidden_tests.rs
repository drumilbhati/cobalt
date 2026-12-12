use std::fmt::Write;
use std::time::{Duration, Instant};

use log_compactor_perf::compactor::compact_logs;

#[test]
fn compact_logs_latency_budget_50k() {
    let mut payload = String::with_capacity(50_000 * 52);
    for i in 0..50_000usize {
        let lvl = if i % 10 == 0 { "ERROR" } else { "INFO" };
        writeln!(
            &mut payload,
            "ts={} svc=svc-{} req=req-{} level={} latency={}",
            1_700_000 + i,
            i % 10,
            i % 40_000,
            lvl,
            (i * 17) % 500
        )
        .unwrap();
    }

    let start = Instant::now();
    let out = compact_logs(&payload);
    let elapsed = start.elapsed();

    assert_eq!(out.len(), 10);
    let total: usize = out.iter().map(|s| s.total).sum();
    assert_eq!(total, 40_000);
    assert!(
        elapsed <= Duration::from_millis(80),
        "compact_logs took {elapsed:?} on 50k lines (budget: 80ms)"
    );
}
