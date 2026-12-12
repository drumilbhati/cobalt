# Multi-Tenant Rate Limiter Contract Extension

## Context

`src/limiter.go` implements a legacy single-tier token-bucket `RateLimiter` used across internal API gateways via `Allow(key string) bool`.

Product teams now need richer rate-limiting primitives without breaking any existing callers.

## Task

1. Preserve 100% backward compatibility for existing callers:
   - `NewRateLimiter(capacity, refillPerSecond float64, clock Clock)`
   - `Allow(key string) bool` (consumes 1 token using the default quota)
2. Extend `RateLimiter` with the following contract:
   - **`SetTier(prefix string, quota QuotaConfig)`** — configures custom `{ Capacity, RefillPerSecond }` overrides for keys matching a prefix (longest matching prefix wins; falls back to the default quota).
   - **`Check(key string, cost float64) (RateLimitDecision, error)`** — returns `{ Allowed, Remaining, RetryAfterMs }`:
     - If `cost <= 0`, return a non-nil `error`.
     - If `cost > quota.Capacity`, return `Allowed: false`, `Remaining`, and `RetryAfterMs: -1` (impossible burst) without modifying tokens.
     - Consumption must be **atomic**: if tokens are insufficient, **do not** deduct partial tokens; compute `RetryAfterMs` as `int64(math.Ceil(((cost - availableTokens) / refillPerSecond) * 1000))`.
   - **`Reset(key string)`** — clears stored bucket state for `key`.

## Public Tests

```bash
go test -v ./tests/public/...
```
