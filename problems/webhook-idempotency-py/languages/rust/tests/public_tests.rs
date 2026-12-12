use std::sync::Arc;

use webhook_idempotency::processor::{InMemoryLedger, LedgerClient, WebhookEvent, WebhookProcessor};
use webhook_idempotency::store::InMemoryIdempotencyStore;

#[test]
fn single_capture_updates_balance() {
    let store = Arc::new(InMemoryIdempotencyStore::new());
    let ledger = Arc::new(InMemoryLedger::new());
    let processor = WebhookProcessor::new(store, ledger.clone());

    let receipt = processor
        .handle(WebhookEvent {
            event_id: "evt_001".to_string(),
            event_type: "payment.captured".to_string(),
            account_id: "acct_a".to_string(),
            amount_cents: 2500,
        })
        .unwrap();
    assert_eq!(receipt.ledger_balance_cents, 2500);
    assert!(!receipt.duplicate);
    assert_eq!(ledger.balance("acct_a"), 2500);
}

#[test]
fn capture_then_refund_updates_balance() {
    let store = Arc::new(InMemoryIdempotencyStore::new());
    let ledger = Arc::new(InMemoryLedger::new());
    let processor = WebhookProcessor::new(store, ledger);

    processor
        .handle(WebhookEvent {
            event_id: "evt_001".to_string(),
            event_type: "payment.captured".to_string(),
            account_id: "acct_a".to_string(),
            amount_cents: 3000,
        })
        .unwrap();
    let receipt = processor
        .handle(WebhookEvent {
            event_id: "evt_002".to_string(),
            event_type: "payment.refunded".to_string(),
            account_id: "acct_a".to_string(),
            amount_cents: 1200,
        })
        .unwrap();
    assert_eq!(receipt.ledger_balance_cents, 1800);
}
