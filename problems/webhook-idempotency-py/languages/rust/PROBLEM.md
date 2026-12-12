# Idempotent Payment Webhook Processor

## Context

`src/processor.rs` and `src/store.rs` implement a payment webhook ingestion service that receives asynchronous events (`payment.captured`, `payment.refunded`) from an external gateway and applies balance updates via an injected `LedgerClient`.

Because the gateway uses at-least-once delivery and retries aggressively on timeouts, webhooks frequently arrive **multiple times**, **concurrently**, or **after a partial failure**.

## Task

1. Make `WebhookProcessor::handle(&self, event: WebhookEvent)` strictly **idempotent** on `event.event_id`:
   - If the same `event_id` with an identical payload has already been **applied**, return the cached receipt (`duplicate: true`) without re-applying the ledger mutation.
   - If the same `event_id` arrives with a **different** payload (`event_type`, `account_id`, or `amount_cents` mismatch), return `WebhookError::IdempotencyConflict`.
   - If a prior attempt **failed transiently** (e.g., `LedgerClient::apply` returned an error), a subsequent retry of the same `event_id` must succeed rather than remaining stuck in `Processing`.
2. Ensure concurrent deliveries of the same `event_id` do not double-charge or double-refund.
3. Preserve all public method signatures in `src/processor.rs` and `src/store.rs`.

## Public Tests

```bash
cargo test --quiet
```
