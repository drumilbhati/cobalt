use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use crate::store::{
    IdempotencyRecord, InMemoryIdempotencyStore, RecordStatus, WebhookError, WebhookReceipt,
};

#[derive(Debug, Clone)]
pub struct WebhookEvent {
    pub event_id: String,
    pub event_type: String,
    pub account_id: String,
    pub amount_cents: i64,
}

impl WebhookEvent {
    pub fn payload_fingerprint(&self) -> String {
        format!("{}|{}|{}", self.event_type, self.account_id, self.amount_cents)
    }
}

pub trait LedgerClient: Send + Sync {
    fn balance(&self, account_id: &str) -> i64;
    fn apply(&self, account_id: &str, delta_cents: i64) -> Result<i64, String>;
}

#[derive(Default)]
pub struct InMemoryLedger {
    balances: Mutex<HashMap<String, i64>>,
}

impl InMemoryLedger {
    pub fn new() -> Self {
        Self::default()
    }
}

impl LedgerClient for InMemoryLedger {
    fn balance(&self, account_id: &str) -> i64 {
        *self.balances.lock().unwrap().get(account_id).unwrap_or(&0)
    }

    fn apply(&self, account_id: &str, delta_cents: i64) -> Result<i64, String> {
        let mut map = self.balances.lock().unwrap();
        let bal = *map.get(account_id).unwrap_or(&0) + delta_cents;
        map.insert(account_id.to_string(), bal);
        Ok(bal)
    }
}

pub struct WebhookProcessor {
    pub store: Arc<InMemoryIdempotencyStore>,
    pub ledger: Arc<dyn LedgerClient>,
}

impl WebhookProcessor {
    pub fn new(store: Arc<InMemoryIdempotencyStore>, ledger: Arc<dyn LedgerClient>) -> Self {
        Self { store, ledger }
    }

    /// BUGS:
    /// 1. Does not check existing records or payload conflicts.
    /// 2. Not safe under concurrent duplicate deliveries.
    /// 3. Leaves stale Processing state if `ledger.apply` fails partway through.
    pub fn handle(&self, event: WebhookEvent) -> Result<WebhookReceipt, WebhookError> {
        let fingerprint = event.payload_fingerprint();
        self.store.put(IdempotencyRecord {
            event_id: event.event_id.clone(),
            payload_fingerprint: fingerprint.clone(),
            status: RecordStatus::Processing,
            receipt: None,
        });

        let delta = if event.event_type == "payment.captured" {
            event.amount_cents
        } else {
            -event.amount_cents
        };

        let new_balance = self
            .ledger
            .apply(&event.account_id, delta)
            .map_err(WebhookError::TransientDownstream)?;

        let receipt = WebhookReceipt {
            event_id: event.event_id.clone(),
            account_id: event.account_id,
            amount_cents: event.amount_cents,
            event_type: event.event_type,
            ledger_balance_cents: new_balance,
            duplicate: false,
        };
        self.store.put(IdempotencyRecord {
            event_id: event.event_id,
            payload_fingerprint: fingerprint,
            status: RecordStatus::Applied,
            receipt: Some(receipt.clone()),
        });
        Ok(receipt)
    }
}
