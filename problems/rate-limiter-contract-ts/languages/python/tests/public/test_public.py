import unittest

from src.clock import FakeClock
from src.limiter import RateLimiter


class PublicLimiterTests(unittest.TestCase):
    def test_legacy_allow_enforces_capacity_and_refills(self) -> None:
        clock = FakeClock(1_000)
        limiter = RateLimiter(capacity=2, refill_per_second=1, clock=clock)

        self.assertTrue(limiter.allow("tenant:free:u1"))
        self.assertTrue(limiter.allow("tenant:free:u1"))
        self.assertFalse(limiter.allow("tenant:free:u1"))

        clock.advance_ms(1_000)
        self.assertTrue(limiter.allow("tenant:free:u1"))
        self.assertFalse(limiter.allow("tenant:free:u1"))
