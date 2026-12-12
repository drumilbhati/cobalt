package webhook_test

import (
	"testing"

	webhook "cobalt.local/webhook/src"
)

func TestSingleCaptureUpdatesBalance(t *testing.T) {
	store := webhook.NewInMemoryIdempotencyStore()
	ledger := webhook.NewInMemoryLedger()
	processor := webhook.NewWebhookProcessor(store, ledger)

	receipt, err := processor.Handle(webhook.WebhookEvent{
		EventID:     "evt_001",
		EventType:   "payment.captured",
		AccountID:   "acct_a",
		AmountCents: 2500,
	})
	if err != nil {
		t.Fatalf("unexpected error: %v", err)
	}
	if receipt.LedgerBalanceCents != 2500 || receipt.Duplicate {
		t.Fatalf("unexpected receipt: %+v", receipt)
	}
	if ledger.Balance("acct_a") != 2500 {
		t.Fatalf("expected balance 2500, got %d", ledger.Balance("acct_a"))
	}
}

func TestCaptureThenRefundUpdatesBalance(t *testing.T) {
	processor := webhook.NewWebhookProcessor(webhook.NewInMemoryIdempotencyStore(), webhook.NewInMemoryLedger())

	if _, err := processor.Handle(webhook.WebhookEvent{
		EventID:     "evt_001",
		EventType:   "payment.captured",
		AccountID:   "acct_a",
		AmountCents: 3000,
	}); err != nil {
		t.Fatalf("unexpected capture error: %v", err)
	}

	receipt, err := processor.Handle(webhook.WebhookEvent{
		EventID:     "evt_002",
		EventType:   "payment.refunded",
		AccountID:   "acct_a",
		AmountCents: 1200,
	})
	if err != nil {
		t.Fatalf("unexpected refund error: %v", err)
	}
	if receipt.LedgerBalanceCents != 1800 {
		t.Fatalf("expected balance 1800, got %d", receipt.LedgerBalanceCents)
	}
}
