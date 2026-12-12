use crate::parser::parse_log_line;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServiceSummary {
    pub service: String,
    pub total: usize,
    pub error_count: usize,
    pub latencies: Vec<u64>,
}

/// BUG (Performance Regression): Uses an O(N^2) linear scan over `seen_keys`
/// and `summaries`.
pub fn compact_logs(raw: &str) -> Vec<ServiceSummary> {
    let mut seen_keys: Vec<String> = Vec::new();
    let mut summaries: Vec<ServiceSummary> = Vec::new();

    for line in raw.lines() {
        let Some(entry) = parse_log_line(line) else {
            continue;
        };

        let dedup_key = format!("{}:::{}", entry.service, entry.request_id);
        if seen_keys.iter().any(|k| k == &dedup_key) {
            continue;
        }
        seen_keys.push(dedup_key);

        let idx = match summaries.iter().position(|s| s.service == entry.service) {
            Some(i) => i,
            None => {
                summaries.push(ServiceSummary {
                    service: entry.service.clone(),
                    total: 0,
                    error_count: 0,
                    latencies: Vec::new(),
                });
                summaries.len() - 1
            }
        };

        summaries[idx].total += 1;
        if entry.level == "ERROR" {
            summaries[idx].error_count += 1;
        }
        summaries[idx].latencies.push(entry.latency_ms);
    }

    summaries.sort_by(|a, b| a.service.cmp(&b.service));
    for s in &mut summaries {
        s.latencies.sort_unstable();
    }
    summaries
}
