# Idempotent Payment Webhook Processor

## Context

`src/processor.go` and `src/store.go` implement a payment webhook ingestion service that receives asynchronous events (`payment.captured`, `payment.refunded`) from an external gateway and applies balance updates via an injected `LedgerClient`.

Because the gateway uses at-least-once delivery and retries aggressively on timeouts, webhooks frequently arrive **multiple times**, **concurrently**, or **after a partial failure**.

## Task

1. Make `WebhookProcessor.Handle(event)` strictly **idempotent** on `event.EventID`:
   - If the same `EventID` with an identical payload has already been **applied**, return the cached receipt (`Duplicate: true`) without re-applying the ledger mutation.
   - If the same `EventID` arrives with a **different** payload (`EventType`, `AccountID`, or `AmountCents` mismatch), return `ErrIdempotencyConflict`.
   - If a prior attempt **failed transiently** (e.g., `LedgerClient.Apply` returned an error), a subsequent retry of the same `EventID` must succeed rather than remaining stuck in `StatusProcessing`.
2. Ensure concurrent deliveries of the same `EventID` do not double-charge or double-refund.
3. Preserve all public method signatures in `src/processor.go` and `src/store.go`.

## Public Tests

```bash
go test -v ./tests/public/...
```
