from dataclasses import dataclass
from typing import Dict, Optional

from src.clock import Clock, SystemClock


@dataclass(frozen=True)
class QuotaConfig:
    capacity: float
    refill_per_second: float


@dataclass(frozen=True)
class RateLimitDecision:
    allowed: bool
    remaining: float
    retry_after_ms: float


@dataclass
class _BucketState:
    tokens: float
    last_refill_ms: int


class RateLimiter:
    def __init__(
        self,
        capacity: float,
        refill_per_second: float,
        clock: Optional[Clock] = None,
    ) -> None:
        self._default_quota = QuotaConfig(
            capacity=capacity,
            refill_per_second=refill_per_second,
        )
        self._clock = clock or SystemClock()
        self._buckets: Dict[str, _BucketState] = {}

    def allow(self, key: str) -> bool:
        now = self._clock.now_ms()
        bucket = self._refill(key, now, self._default_quota)
        if bucket.tokens < 1.0:
            return False
        bucket.tokens -= 1.0
        return True

    def set_tier(self, prefix: str, quota: QuotaConfig) -> None:
        raise NotImplementedError("Not implemented: set_tier")

    def check(self, key: str, cost: float = 1.0) -> RateLimitDecision:
        raise NotImplementedError("Not implemented: check")

    def reset(self, key: str) -> None:
        raise NotImplementedError("Not implemented: reset")

    def _refill(self, key: str, now_ms: int, quota: QuotaConfig) -> _BucketState:
        bucket = self._buckets.get(key)
        if bucket is None:
            bucket = _BucketState(tokens=quota.capacity, last_refill_ms=now_ms)
            self._buckets[key] = bucket
            return bucket
        elapsed_sec = max(0.0, (now_ms - bucket.last_refill_ms) / 1000.0)
        bucket.tokens = min(quota.capacity, bucket.tokens + elapsed_sec * quota.refill_per_second)
        bucket.last_refill_ms = now_ms
        return bucket
