use std::sync::{Arc, Mutex};

use rate_limiter_contract::clock::FakeClock;
use rate_limiter_contract::limiter::{QuotaConfig, RateLimitDecision, RateLimiter};

#[test]
fn check_returns_remaining_and_atomic_retry_after() {
    let clock = Arc::new(Mutex::new(FakeClock::new(0)));
    let mut limiter = RateLimiter::new(5.0, 2.0, clock);

    let d1 = limiter.check("k1", 3.0).unwrap();
    assert_eq!(
        d1,
        RateLimitDecision {
            allowed: true,
            remaining: 2.0,
            retry_after_ms: 0
        }
    );

    let d2 = limiter.check("k1", 4.0).unwrap();
    assert!(!d2.allowed);
    assert_eq!(d2.remaining, 2.0);
    assert_eq!(d2.retry_after_ms, 1000);

    let d3 = limiter.check("k1", 2.0).unwrap();
    assert_eq!(
        d3,
        RateLimitDecision {
            allowed: true,
            remaining: 0.0,
            retry_after_ms: 0
        }
    );
}

#[test]
fn set_tier_longest_prefix_and_reset() {
    let clock = Arc::new(Mutex::new(FakeClock::new(0)));
    let mut limiter = RateLimiter::new(2.0, 1.0, clock);

    limiter.set_tier(
        "tenant:",
        QuotaConfig {
            capacity: 5.0,
            refill_per_second: 1.0,
        },
    );
    limiter.set_tier(
        "tenant:enterprise:",
        QuotaConfig {
            capacity: 10.0,
            refill_per_second: 5.0,
        },
    );

    assert!(limiter.check("tenant:enterprise:acme", 8.0).unwrap().allowed);
    assert!(!limiter.check("tenant:enterprise:acme", 8.0).unwrap().allowed);

    limiter.reset("tenant:enterprise:acme");
    assert!(limiter.check("tenant:enterprise:acme", 8.0).unwrap().allowed);
}
