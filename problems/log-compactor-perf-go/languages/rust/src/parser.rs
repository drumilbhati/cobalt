use std::collections::HashMap;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogEntry {
    pub timestamp: i64,
    pub service: String,
    pub request_id: String,
    pub level: String,
    pub latency_ms: u64,
}

/// NOTE: Allocates heavily via Vec/HashMap/String conversions on every line.
pub fn parse_log_line(line: &str) -> Option<LogEntry> {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return None;
    }

    let mut kv: HashMap<String, String> = HashMap::new();
    for field in trimmed.split_whitespace() {
        if let Some((k, v)) = field.split_once('=') {
            kv.insert(k.to_lowercase(), v.to_string());
        }
    }

    let service = kv.get("svc")?.clone();
    let request_id = kv.get("req")?.clone();
    let level = kv.get("level")?.clone();
    if service.is_empty() || request_id.is_empty() || level.is_empty() {
        return None;
    }

    let timestamp: i64 = kv.get("ts")?.parse().ok()?;
    let latency_ms: u64 = kv.get("latency")?.parse().ok()?;

    Some(LogEntry {
        timestamp,
        service,
        request_id,
        level,
        latency_ms,
    })
}
