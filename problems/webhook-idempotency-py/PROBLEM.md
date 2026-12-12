# Idempotent Payment Webhook Processor

## Context

`src/processor.py` and `src/store.py` implement a payment webhook ingestion service that receives asynchronous events (`payment.captured`, `payment.refunded`) from an external gateway and applies balance updates via an injected `LedgerClient`.

Because the gateway uses at-least-once delivery and retries aggressively on timeouts, webhooks frequently arrive **multiple times**, **concurrently**, or **after a partial failure**.

## Task

1. Make `WebhookProcessor.handle(event)` strictly **idempotent** on `event.event_id`:
   - If the same `event_id` with an identical payload has already been **applied**, return the cached receipt without re-applying the ledger mutation.
   - If the same `event_id` arrives with a **different** payload (`amount_cents` or `account_id` mismatch), raise `IdempotencyConflictError`.
   - If a prior attempt **failed transiently** (e.g., `LedgerClient.apply` raised an exception), a subsequent retry of the same `event_id` must be allowed to succeed rather than getting stuck in a permanent `PROCESSING` state.
2. Ensure concurrent deliveries of the same `event_id` do not double-charge or double-refund.
3. Preserve all public method signatures in `src/processor.py` and `src/store.py`.

## Public Tests

```bash
python3 -m unittest discover -s tests/public -v
```
