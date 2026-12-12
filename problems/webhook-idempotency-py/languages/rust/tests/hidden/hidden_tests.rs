use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use webhook_idempotency::processor::{InMemoryLedger, LedgerClient, WebhookEvent, WebhookProcessor};
use webhook_idempotency::store::{InMemoryIdempotencyStore, WebhookError};

struct FlakyLedger {
    inner: InMemoryLedger,
    remaining_failures: AtomicUsize,
}

impl FlakyLedger {
    fn new(fail_times: usize) -> Self {
        Self {
            inner: InMemoryLedger::new(),
            remaining_failures: AtomicUsize::new(fail_times),
        }
    }
}

impl LedgerClient for FlakyLedger {
    fn balance(&self, account_id: &str) -> i64 {
        self.inner.balance(account_id)
    }

    fn apply(&self, account_id: &str, delta_cents: i64) -> Result<i64, String> {
        let prev = self.remaining_failures.load(Ordering::SeqCst);
        if prev > 0
            && self
                .remaining_failures
                .compare_exchange(prev, prev - 1, Ordering::SeqCst, Ordering::SeqCst)
                .is_ok()
        {
            return Err("transient downstream timeout".to_string());
        }
        thread::sleep(Duration::from_millis(20));
        self.inner.apply(account_id, delta_cents)
    }
}

#[test]
fn duplicate_delivery_is_idempotent() {
    let ledger = Arc::new(InMemoryLedger::new());
    let processor = WebhookProcessor::new(Arc::new(InMemoryIdempotencyStore::new()), ledger.clone());
    let ev = WebhookEvent {
        event_id: "evt_dup".to_string(),
        event_type: "payment.captured".to_string(),
        account_id: "acct_1".to_string(),
        amount_cents: 1000,
    };

    let r1 = processor.handle(ev.clone()).unwrap();
    let r2 = processor.handle(ev).unwrap();
    assert!(!r1.duplicate);
    assert!(r2.duplicate);
    assert_eq!(r2.ledger_balance_cents, 1000);
    assert_eq!(ledger.balance("acct_1"), 1000);
}

#[test]
fn conflicting_payload_returns_conflict_error() {
    let processor = WebhookProcessor::new(
        Arc::new(InMemoryIdempotencyStore::new()),
        Arc::new(InMemoryLedger::new()),
    );
    processor
        .handle(WebhookEvent {
            event_id: "evt_c".to_string(),
            event_type: "payment.captured".to_string(),
            account_id: "acct_1".to_string(),
            amount_cents: 1000,
        })
        .unwrap();

    let err = processor
        .handle(WebhookEvent {
            event_id: "evt_c".to_string(),
            event_type: "payment.captured".to_string(),
            account_id: "acct_1".to_string(),
            amount_cents: 9999,
        })
        .unwrap_err();
    assert!(matches!(err, WebhookError::IdempotencyConflict(_)));
}

#[test]
fn retry_succeeds_after_transient_failure() {
    let ledger = Arc::new(FlakyLedger::new(1));
    let processor = WebhookProcessor::new(Arc::new(InMemoryIdempotencyStore::new()), ledger.clone());
    let ev = WebhookEvent {
        event_id: "evt_flaky".to_string(),
        event_type: "payment.captured".to_string(),
        account_id: "acct_1".to_string(),
        amount_cents: 500,
    };

    assert!(processor.handle(ev.clone()).is_err());
    let receipt = processor.handle(ev).unwrap();
    assert_eq!(receipt.ledger_balance_cents, 500);
    assert_eq!(ledger.balance("acct_1"), 500);
}

#[test]
fn concurrent_duplicates_apply_exactly_once() {
    let ledger = Arc::new(FlakyLedger::new(0));
    let processor = Arc::new(WebhookProcessor::new(
        Arc::new(InMemoryIdempotencyStore::new()),
        ledger.clone(),
    ));
    let ev = WebhookEvent {
        event_id: "evt_race".to_string(),
        event_type: "payment.captured".to_string(),
        account_id: "acct_race".to_string(),
        amount_cents: 700,
    };

    let handles: Vec<_> = (0..8)
        .map(|_| {
            let p = processor.clone();
            let e = ev.clone();
            thread::spawn(move || p.handle(e).unwrap())
        })
        .collect();
    let results: Vec<_> = handles.into_iter().map(|h| h.join().unwrap()).collect();

    assert_eq!(ledger.balance("acct_race"), 700);
    assert_eq!(results.iter().filter(|r| !r.duplicate).count(), 1);
}
