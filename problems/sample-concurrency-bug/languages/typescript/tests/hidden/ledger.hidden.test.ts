import assert from "node:assert/strict";
import test from "node:test";

import { Ledger } from "../../src/ledger.ts";

test("opposite-direction concurrent transfers do not deadlock", async () => {
  const ledger = new Ledger([
    [1, 10_000],
    [2, 10_000],
  ]);

  const work = Promise.all([
    (async () => {
      for (let i = 0; i < 20; i++) {
        await ledger.transfer(1, 2, 1);
      }
    })(),
    (async () => {
      for (let i = 0; i < 20; i++) {
        await ledger.transfer(2, 1, 1);
      }
    })(),
  ]);

  const timeout = new Promise<never>((_, reject) =>
    setTimeout(() => reject(new Error("deadlock detected under concurrent transfers")), 1500)
  );

  await Promise.race([work, timeout]);
  assert.equal(ledger.balance(1), 10_000);
  assert.equal(ledger.balance(2), 10_000);
});
