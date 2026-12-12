# Idempotent Payment Webhook Processor

## Context

`src/processor.ts` and `src/store.ts` implement a payment webhook ingestion service that receives asynchronous events (`payment.captured`, `payment.refunded`) from an external gateway and applies balance updates via an injected `LedgerClient`.

Because the gateway uses at-least-once delivery and retries aggressively on timeouts, webhooks frequently arrive **multiple times**, **concurrently**, or **after a partial failure**.

## Task

1. Make `WebhookProcessor.handle(event)` strictly **idempotent** on `event.eventId`:
   - If the same `eventId` with an identical payload has already been **applied**, return the cached receipt (`duplicate: true`) without re-applying the ledger mutation.
   - If the same `eventId` arrives with a **different** payload (`eventType`, `accountId`, or `amountCents` mismatch), throw `IdempotencyConflictError`.
   - If a prior attempt **failed transiently** (e.g., `LedgerClient.apply` rejected), a subsequent retry of the same `eventId` must succeed rather than remaining stuck in `processing`.
2. Ensure concurrent `Promise.all` deliveries of the same `eventId` do not double-charge or double-refund.
3. Preserve all public method signatures in `src/processor.ts` and `src/store.ts`.

## Public Tests

```bash
node --test tests/public/webhook.public.test.ts
```
