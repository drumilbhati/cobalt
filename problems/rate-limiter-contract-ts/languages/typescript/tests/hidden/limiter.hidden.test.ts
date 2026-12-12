import assert from "node:assert/strict";
import test from "node:test";

import { FakeClock } from "../../src/clock.ts";
import { RateLimiter } from "../../src/limiter.ts";

test("check() returns remaining tokens and accurate retryAfterMs without deducting on failure", () => {
  const clock = new FakeClock(0);
  const limiter = new RateLimiter({ capacity: 5, refillPerSecond: 2, clock });

  const d1 = limiter.check("k1", 3);
  assert.deepEqual(d1, { allowed: true, remaining: 2, retryAfterMs: 0 });

  // Requesting 4 when only 2 remain must fail atomically and leave 2 remaining
  const d2 = limiter.check("k1", 4);
  assert.equal(d2.allowed, false);
  assert.equal(d2.remaining, 2);
  assert.equal(d2.retryAfterMs, 1000);

  // Subsequent cost=2 must still succeed because failed check(4) didn't deduct tokens
  const d3 = limiter.check("k1", 2);
  assert.deepEqual(d3, { allowed: true, remaining: 0, retryAfterMs: 0 });
});

test("setTier() selects longest matching prefix and reset() restores full capacity", () => {
  const clock = new FakeClock(0);
  const limiter = new RateLimiter({ capacity: 2, refillPerSecond: 1, clock });

  limiter.setTier("tenant:", { capacity: 5, refillPerSecond: 1 });
  limiter.setTier("tenant:enterprise:", { capacity: 10, refillPerSecond: 5 });

  assert.equal(limiter.check("tenant:enterprise:acme", 8).allowed, true);
  assert.equal(limiter.check("tenant:enterprise:acme", 8).allowed, false);

  limiter.reset("tenant:enterprise:acme");
  assert.equal(limiter.check("tenant:enterprise:acme", 8).allowed, true);
});
