import assert from "node:assert/strict";
import test from "node:test";

import { FakeClock } from "../../src/clock.ts";
import { RateLimiter } from "../../src/limiter.ts";

test("legacy allow(key) enforces capacity and refills over time", () => {
  const clock = new FakeClock(1_000);
  const limiter = new RateLimiter({ capacity: 2, refillPerSecond: 1, clock });

  assert.equal(limiter.allow("tenant:free:u1"), true);
  assert.equal(limiter.allow("tenant:free:u1"), true);
  assert.equal(limiter.allow("tenant:free:u1"), false);

  clock.advanceMs(1_000);
  assert.equal(limiter.allow("tenant:free:u1"), true);
  assert.equal(limiter.allow("tenant:free:u1"), false);
});
