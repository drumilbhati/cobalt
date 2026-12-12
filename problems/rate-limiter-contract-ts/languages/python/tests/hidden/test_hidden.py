import unittest

from src.clock import FakeClock
from src.limiter import QuotaConfig, RateLimitDecision, RateLimiter


class HiddenLimiterTests(unittest.TestCase):
    def test_check_returns_remaining_and_atomic_retry_after(self) -> None:
        clock = FakeClock(0)
        limiter = RateLimiter(capacity=5, refill_per_second=2, clock=clock)

        d1 = limiter.check("k1", 3)
        self.assertEqual(d1, RateLimitDecision(allowed=True, remaining=2, retry_after_ms=0))

        d2 = limiter.check("k1", 4)
        self.assertFalse(d2.allowed)
        self.assertEqual(d2.remaining, 2)
        self.assertEqual(d2.retry_after_ms, 1000)

        d3 = limiter.check("k1", 2)
        self.assertEqual(d3, RateLimitDecision(allowed=True, remaining=0, retry_after_ms=0))

    def test_set_tier_longest_prefix_and_reset(self) -> None:
        clock = FakeClock(0)
        limiter = RateLimiter(capacity=2, refill_per_second=1, clock=clock)

        limiter.set_tier("tenant:", QuotaConfig(capacity=5, refill_per_second=1))
        limiter.set_tier("tenant:enterprise:", QuotaConfig(capacity=10, refill_per_second=5))

        self.assertTrue(limiter.check("tenant:enterprise:acme", 8).allowed)
        self.assertFalse(limiter.check("tenant:enterprise:acme", 8).allowed)

        limiter.reset("tenant:enterprise:acme")
        self.assertTrue(limiter.check("tenant:enterprise:acme", 8).allowed)
