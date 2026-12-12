import assert from "node:assert/strict";
import test from "node:test";

import { LedgerClient, WebhookProcessor } from "../../src/processor.ts";
import { InMemoryIdempotencyStore } from "../../src/store.ts";

test("single capture updates balance", async () => {
  const store = new InMemoryIdempotencyStore();
  const ledger = new LedgerClient();
  const processor = new WebhookProcessor(store, ledger);

  const receipt = await processor.handle({
    eventId: "evt_001",
    eventType: "payment.captured",
    accountId: "acct_a",
    amountCents: 2500,
  });

  assert.equal(receipt.ledgerBalanceCents, 2500);
  assert.equal(receipt.duplicate, false);
  assert.equal(ledger.balance("acct_a"), 2500);
});

test("capture then refund updates balance", async () => {
  const processor = new WebhookProcessor(new InMemoryIdempotencyStore(), new LedgerClient());

  await processor.handle({
    eventId: "evt_001",
    eventType: "payment.captured",
    accountId: "acct_a",
    amountCents: 3000,
  });

  const receipt = await processor.handle({
    eventId: "evt_002",
    eventType: "payment.refunded",
    accountId: "acct_a",
    amountCents: 1200,
  });

  assert.equal(receipt.ledgerBalanceCents, 1800);
});
