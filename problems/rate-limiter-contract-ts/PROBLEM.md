# Multi-Tenant Rate Limiter Contract Extension

## Context

`src/limiter.ts` implements a legacy single-tier token-bucket `RateLimiter` used across internal API gateways via `allow(key: string): boolean`.

Product teams now need richer rate-limiting primitives without breaking any existing callers.

## Task

1. Preserve 100% backward compatibility for existing callers:
   - `new RateLimiter({ capacity, refillPerSecond, clock })`
   - `allow(key: string): boolean` (consumes 1 token using the default quota)
2. Extend `RateLimiter` with the following contract:
   - **`setTier(prefix: string, quota: QuotaConfig): void`** — configures custom `{ capacity, refillPerSecond }` overrides for keys matching a prefix (longest matching prefix wins; falls back to the default quota).
   - **`check(key: string, cost?: number): RateLimitDecision`** — returns `{ allowed: boolean, remaining: number, retryAfterMs: number }`:
     - Default `cost` is `1`.
     - If `cost <= 0`, throw an `Error`.
     - If `cost > quota.capacity`, return `{ allowed: false, remaining, retryAfterMs: Infinity }` without modifying tokens.
     - Consumption must be **atomic**: if tokens are insufficient, **do not** deduct partial tokens; compute `retryAfterMs` as `Math.ceil(((cost - availableTokens) / refillPerSecond) * 1000)`.
   - **`reset(key: string): void`** — clears stored bucket state for `key`.

## Public Tests

```bash
node --test tests/public/limiter.public.test.ts
```
