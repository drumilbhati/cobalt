# Multi-Tenant Rate Limiter Contract Extension

## Context

`src/limiter.py` implements a legacy single-tier token-bucket `RateLimiter` used across internal API gateways via `allow(key: str) -> bool`.

Product teams now need richer rate-limiting primitives without breaking any existing callers.

## Task

1. Preserve 100% backward compatibility for existing callers:
   - `RateLimiter(capacity, refill_per_second, clock=None)`
   - `allow(key: str) -> bool` (consumes 1 token using the default quota)
2. Extend `RateLimiter` with the following contract:
   - **`set_tier(prefix: str, quota: QuotaConfig) -> None`** — configures custom `{ capacity, refill_per_second }` overrides for keys matching a prefix (longest matching prefix wins; falls back to the default quota).
   - **`check(key: str, cost: float = 1.0) -> RateLimitDecision`** — returns `RateLimitDecision(allowed, remaining, retry_after_ms)`:
     - If `cost <= 0`, raise `ValueError`.
     - If `cost > quota.capacity`, return `RateLimitDecision(False, remaining, math.inf)` without modifying tokens.
     - Consumption must be **atomic**: if tokens are insufficient, **do not** deduct partial tokens; compute `retry_after_ms` as `math.ceil(((cost - available_tokens) / refill_per_second) * 1000)`.
   - **`reset(key: str) -> None`** — clears stored bucket state for `key`.

## Public Tests

```bash
python3 -m unittest discover -s tests/public -v
```
