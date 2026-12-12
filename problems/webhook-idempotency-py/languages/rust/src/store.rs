use std::collections::HashMap;
use std::sync::Mutex;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecordStatus {
    Processing,
    Applied,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WebhookReceipt {
    pub event_id: String,
    pub account_id: String,
    pub amount_cents: i64,
    pub event_type: String,
    pub ledger_balance_cents: i64,
    pub duplicate: bool,
}

#[derive(Debug, Clone)]
pub struct IdempotencyRecord {
    pub event_id: String,
    pub payload_fingerprint: String,
    pub status: RecordStatus,
    pub receipt: Option<WebhookReceipt>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WebhookError {
    IdempotencyConflict(String),
    TransientDownstream(String),
}

pub struct InMemoryIdempotencyStore {
    records: Mutex<HashMap<String, IdempotencyRecord>>,
}

impl Default for InMemoryIdempotencyStore {
    fn default() -> Self {
        Self::new()
    }
}

impl InMemoryIdempotencyStore {
    pub fn new() -> Self {
        Self {
            records: Mutex::new(HashMap::new()),
        }
    }

    pub fn get(&self, event_id: &str) -> Option<IdempotencyRecord> {
        self.records.lock().unwrap().get(event_id).cloned()
    }

    pub fn put(&self, record: IdempotencyRecord) {
        self.records
            .lock()
            .unwrap()
            .insert(record.event_id.clone(), record);
    }

    pub fn delete(&self, event_id: &str) {
        self.records.lock().unwrap().remove(event_id);
    }
}
