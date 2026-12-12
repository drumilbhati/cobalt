import assert from "node:assert/strict";
import test from "node:test";

import { LedgerClient, type WebhookEvent, WebhookProcessor } from "../../src/processor.ts";
import { IdempotencyConflictError, InMemoryIdempotencyStore } from "../../src/store.ts";

class FlakyLedger extends LedgerClient {
  private remainingFailures: number;

  constructor(failTimes = 1) {
    super();
    this.remainingFailures = failTimes;
  }

  override async apply(accountId: string, deltaCents: number): Promise<number> {
    if (this.remainingFailures > 0) {
      this.remainingFailures -= 1;
      throw new Error("transient downstream timeout");
    }
    await new Promise<void>((resolve) => setTimeout(resolve, 20));
    return super.apply(accountId, deltaCents);
  }
}

test("duplicate delivery is idempotent", async () => {
  const processor = new WebhookProcessor(new InMemoryIdempotencyStore(), new LedgerClient());
  const ev: WebhookEvent = {
    eventId: "evt_dup",
    eventType: "payment.captured",
    accountId: "acct_1",
    amountCents: 1000,
  };

  const r1 = await processor.handle(ev);
  const r2 = await processor.handle(ev);
  assert.equal(r1.duplicate, false);
  assert.equal(r2.duplicate, true);
  assert.equal(r2.ledgerBalanceCents, 1000);
  assert.equal(processor.ledger.balance("acct_1"), 1000);
});

test("conflicting payload throws IdempotencyConflictError", async () => {
  const processor = new WebhookProcessor(new InMemoryIdempotencyStore(), new LedgerClient());
  await processor.handle({
    eventId: "evt_c",
    eventType: "payment.captured",
    accountId: "acct_1",
    amountCents: 1000,
  });

  await assert.rejects(
    () =>
      processor.handle({
        eventId: "evt_c",
        eventType: "payment.captured",
        accountId: "acct_1",
        amountCents: 9999,
      }),
    IdempotencyConflictError
  );
});

test("retry succeeds after transient failure", async () => {
  const ledger = new FlakyLedger(1);
  const processor = new WebhookProcessor(new InMemoryIdempotencyStore(), ledger);
  const ev: WebhookEvent = {
    eventId: "evt_flaky",
    eventType: "payment.captured",
    accountId: "acct_1",
    amountCents: 500,
  };

  await assert.rejects(() => processor.handle(ev), /transient downstream timeout/);
  const receipt = await processor.handle(ev);
  assert.equal(receipt.ledgerBalanceCents, 500);
  assert.equal(ledger.balance("acct_1"), 500);
});

test("concurrent duplicates apply exactly once", async () => {
  const ledger = new FlakyLedger(0);
  const processor = new WebhookProcessor(new InMemoryIdempotencyStore(), ledger);
  const ev: WebhookEvent = {
    eventId: "evt_race",
    eventType: "payment.captured",
    accountId: "acct_race",
    amountCents: 700,
  };

  const results = await Promise.all(Array.from({ length: 8 }, () => processor.handle(ev)));
  assert.equal(ledger.balance("acct_race"), 700);
  assert.equal(results.filter((r) => !r.duplicate).length, 1);
});
