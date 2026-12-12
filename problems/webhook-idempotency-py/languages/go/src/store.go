package webhook

import (
	"errors"
	"sync"
)

type RecordStatus string

const (
	StatusProcessing RecordStatus = "processing"
	StatusApplied    RecordStatus = "applied"
)

var ErrIdempotencyConflict = errors.New("idempotency conflict: payload mismatch")

type WebhookReceipt struct {
	EventID            string
	AccountID          string
	AmountCents        int64
	EventType          string
	LedgerBalanceCents int64
	Duplicate          bool
}

type IdempotencyRecord struct {
	EventID            string
	PayloadFingerprint string
	Status             RecordStatus
	Receipt            *WebhookReceipt
}

type InMemoryIdempotencyStore struct {
	mu      sync.Mutex
	records map[string]IdempotencyRecord
}

func NewInMemoryIdempotencyStore() *InMemoryIdempotencyStore {
	return &InMemoryIdempotencyStore{
		records: make(map[string]IdempotencyRecord),
	}
}

func (s *InMemoryIdempotencyStore) Get(eventID string) (IdempotencyRecord, bool) {
	s.mu.Lock()
	defer s.mu.Unlock()
	rec, ok := s.records[eventID]
	return rec, ok
}

func (s *InMemoryIdempotencyStore) Put(record IdempotencyRecord) {
	s.mu.Lock()
	defer s.mu.Unlock()
	s.records[record.EventID] = record
}

func (s *InMemoryIdempotencyStore) Delete(eventID string) {
	s.mu.Lock()
	defer s.mu.Unlock()
	delete(s.records, eventID)
}
