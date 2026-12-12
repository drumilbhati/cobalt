# Multi-Tenant Rate Limiter Contract Extension

## Context

`src/limiter.rs` implements a legacy single-tier token-bucket `RateLimiter` used across internal API gateways via `allow(&mut self, key: &str) -> bool`.

Product teams now need richer rate-limiting primitives without breaking any existing callers.

## Task

1. Preserve 100% backward compatibility for existing callers:
   - `RateLimiter::new(capacity, refill_per_second, clock)`
   - `allow(&mut self, key: &str) -> bool` (consumes 1 token using the default quota)
2. Extend `RateLimiter` with the following contract:
   - **`set_tier(&mut self, prefix: &str, quota: QuotaConfig)`** — configures custom `{ capacity, refill_per_second }` overrides for keys matching a prefix (longest matching prefix wins; falls back to the default quota).
   - **`check(&mut self, key: &str, cost: f64) -> Result<RateLimitDecision, &'static str>`** — returns `{ allowed, remaining, retry_after_ms }`:
     - If `cost <= 0.0`, return `Err(...)`.
     - If `cost > quota.capacity`, return `Ok(RateLimitDecision { allowed: false, remaining, retry_after_ms: u64::MAX })` without modifying tokens.
     - Consumption must be **atomic**: if tokens are insufficient, **do not** deduct partial tokens; compute `retry_after_ms` as `(((cost - available) / refill_per_second) * 1000.0).ceil() as u64`.
   - **`reset(&mut self, key: &str)`** — clears stored bucket state for `key`.

## Public Tests

```bash
cargo test --quiet
```
