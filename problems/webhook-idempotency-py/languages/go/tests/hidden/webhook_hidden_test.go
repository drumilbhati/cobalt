package webhook_test

import (
	"errors"
	"sync"
	"sync/atomic"
	"testing"
	"time"

	webhook "cobalt.local/webhook/src"
)

type flakyLedger struct {
	inner             *webhook.InMemoryLedger
	remainingFailures atomic.Int32
}

func newFlakyLedger(failTimes int32) *flakyLedger {
	fl := &flakyLedger{inner: webhook.NewInMemoryLedger()}
	fl.remainingFailures.Store(failTimes)
	return fl
}

func (f *flakyLedger) Balance(accountID string) int64 {
	return f.inner.Balance(accountID)
}

func (f *flakyLedger) Apply(accountID string, deltaCents int64) (int64, error) {
	if f.remainingFailures.Add(-1) >= 0 {
		return 0, errors.New("transient downstream timeout")
	}
	time.Sleep(20 * time.Millisecond)
	return f.inner.Apply(accountID, deltaCents)
}

func TestDuplicateDeliveryIsIdempotent(t *testing.T) {
	processor := webhook.NewWebhookProcessor(webhook.NewInMemoryIdempotencyStore(), webhook.NewInMemoryLedger())
	ev := webhook.WebhookEvent{EventID: "evt_dup", EventType: "payment.captured", AccountID: "acct_1", AmountCents: 1000}

	r1, err := processor.Handle(ev)
	if err != nil {
		t.Fatalf("first handle failed: %v", err)
	}
	r2, err := processor.Handle(ev)
	if err != nil {
		t.Fatalf("second handle failed: %v", err)
	}
	if r1.Duplicate || !r2.Duplicate || r2.LedgerBalanceCents != 1000 || processor.Ledger.Balance("acct_1") != 1000 {
		t.Fatalf("unexpected idempotency result: r1=%+v r2=%+v bal=%d", r1, r2, processor.Ledger.Balance("acct_1"))
	}
}

func TestConflictingPayloadReturnsConflictError(t *testing.T) {
	processor := webhook.NewWebhookProcessor(webhook.NewInMemoryIdempotencyStore(), webhook.NewInMemoryLedger())
	_, _ = processor.Handle(webhook.WebhookEvent{EventID: "evt_c", EventType: "payment.captured", AccountID: "acct_1", AmountCents: 1000})

	_, err := processor.Handle(webhook.WebhookEvent{EventID: "evt_c", EventType: "payment.captured", AccountID: "acct_1", AmountCents: 9999})
	if !errors.Is(err, webhook.ErrIdempotencyConflict) {
		t.Fatalf("expected ErrIdempotencyConflict, got %v", err)
	}
}

func TestRetrySucceedsAfterTransientFailure(t *testing.T) {
	ledger := newFlakyLedger(1)
	processor := webhook.NewWebhookProcessor(webhook.NewInMemoryIdempotencyStore(), ledger)
	ev := webhook.WebhookEvent{EventID: "evt_flaky", EventType: "payment.captured", AccountID: "acct_1", AmountCents: 500}

	if _, err := processor.Handle(ev); err == nil {
		t.Fatal("expected initial transient failure")
	}
	receipt, err := processor.Handle(ev)
	if err != nil || receipt.LedgerBalanceCents != 500 || ledger.Balance("acct_1") != 500 {
		t.Fatalf("expected retry to succeed cleanly, err=%v receipt=%+v", err, receipt)
	}
}

func TestConcurrentDuplicatesApplyExactlyOnce(t *testing.T) {
	ledger := newFlakyLedger(0)
	processor := webhook.NewWebhookProcessor(webhook.NewInMemoryIdempotencyStore(), ledger)
	ev := webhook.WebhookEvent{EventID: "evt_race", EventType: "payment.captured", AccountID: "acct_race", AmountCents: 700}

	var wg sync.WaitGroup
	var mu sync.Mutex
	var receipts []webhook.WebhookReceipt

	for i := 0; i < 8; i++ {
		wg.Add(1)
		go func() {
			defer wg.Done()
			r, err := processor.Handle(ev)
			if err != nil {
				t.Errorf("unexpected error: %v", err)
				return
			}
			mu.Lock()
			receipts = append(receipts, r)
			mu.Unlock()
		}()
	}
	wg.Wait()

	if ledger.Balance("acct_race") != 700 {
		t.Fatalf("expected balance 700, got %d", ledger.Balance("acct_race"))
	}
	nonDup := 0
	for _, r := range receipts {
		if !r.Duplicate {
			nonDup++
		}
	}
	if nonDup != 1 {
		t.Fatalf("expected exactly 1 non-duplicate receipt, got %d", nonDup)
	}
}
