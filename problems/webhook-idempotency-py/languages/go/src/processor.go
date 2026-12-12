package webhook

import (
	"fmt"
	"sync"
)

type WebhookEvent struct {
	EventID     string
	EventType   string
	AccountID   string
	AmountCents int64
}

func (e WebhookEvent) PayloadFingerprint() string {
	return fmt.Sprintf("%s|%s|%d", e.EventType, e.AccountID, e.AmountCents)
}

type LedgerClient interface {
	Balance(accountID string) int64
	Apply(accountID string, deltaCents int64) (int64, error)
}

type InMemoryLedger struct {
	mu       sync.Mutex
	balances map[string]int64
}

func NewInMemoryLedger() *InMemoryLedger {
	return &InMemoryLedger{balances: make(map[string]int64)}
}

func (l *InMemoryLedger) Balance(accountID string) int64 {
	l.mu.Lock()
	defer l.mu.Unlock()
	return l.balances[accountID]
}

func (l *InMemoryLedger) Apply(accountID string, deltaCents int64) (int64, error) {
	l.mu.Lock()
	defer l.mu.Unlock()
	l.balances[accountID] += deltaCents
	return l.balances[accountID], nil
}

type WebhookProcessor struct {
	Store  *InMemoryIdempotencyStore
	Ledger LedgerClient
}

func NewWebhookProcessor(store *InMemoryIdempotencyStore, ledger LedgerClient) *WebhookProcessor {
	return &WebhookProcessor{Store: store, Ledger: ledger}
}

// Handle processes an incoming webhook event.
// BUGS:
// 1. Does not check existing records or payload conflicts.
// 2. Not safe under concurrent duplicate deliveries.
// 3. Leaves stale PROCESSING state if Ledger.Apply returns an error.
func (p *WebhookProcessor) Handle(event WebhookEvent) (WebhookReceipt, error) {
	fp := event.PayloadFingerprint()
	p.Store.Put(IdempotencyRecord{
		EventID:            event.EventID,
		PayloadFingerprint: fp,
		Status:             StatusProcessing,
	})

	delta := event.AmountCents
	if event.EventType != "payment.captured" {
		delta = -event.AmountCents
	}
	newBalance, err := p.Ledger.Apply(event.AccountID, delta)
	if err != nil {
		return WebhookReceipt{}, err
	}

	receipt := WebhookReceipt{
		EventID:            event.EventID,
		AccountID:          event.AccountID,
		AmountCents:        event.AmountCents,
		EventType:          event.EventType,
		LedgerBalanceCents: newBalance,
		Duplicate:          false,
	}
	p.Store.Put(IdempotencyRecord{
		EventID:            event.EventID,
		PayloadFingerprint: fp,
		Status:             StatusApplied,
		Receipt:            &receipt,
	})
	return receipt, nil
}
