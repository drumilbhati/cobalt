use log_compactor_perf::compactor::{compact_logs, ServiceSummary};

#[test]
fn basic_deduplication_and_sorting() {
    let raw = "
ts=100 svc=billing req=r2 level=INFO latency=40
ts=101 svc=auth req=r1 level=ERROR latency=12
ts=102 svc=billing req=r1 level=INFO latency=15
ts=103 svc=billing req=r2 level=ERROR latency=999
malformed line here
";
    let got = compact_logs(raw);
    let want = vec![
        ServiceSummary {
            service: "auth".to_string(),
            total: 1,
            error_count: 1,
            latencies: vec![12],
        },
        ServiceSummary {
            service: "billing".to_string(),
            total: 2,
            error_count: 0,
            latencies: vec![15, 40],
        },
    ];
    assert_eq!(got, want);
}
