import assert from "node:assert/strict";
import test from "node:test";

import { Ledger } from "../../src/ledger.ts";

test("single transfer updates both accounts", async () => {
  const ledger = new Ledger([
    [1, 1000],
    [2, 500],
  ]);
  await ledger.transfer(1, 2, 250);
  assert.equal(ledger.balance(1), 750);
  assert.equal(ledger.balance(2), 750);
});

test("insufficient funds leaves balances unchanged", async () => {
  const ledger = new Ledger([
    [1, 100],
    [2, 500],
  ]);
  await assert.rejects(() => ledger.transfer(1, 2, 200), /insufficient funds/);
  assert.equal(ledger.balance(1), 100);
  assert.equal(ledger.balance(2), 500);
});
