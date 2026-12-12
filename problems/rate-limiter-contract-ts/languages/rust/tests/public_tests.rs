use std::sync::{Arc, Mutex};

use rate_limiter_contract::clock::FakeClock;
use rate_limiter_contract::limiter::RateLimiter;

#[test]
fn legacy_allow_enforces_capacity_and_refills() {
    let clock = Arc::new(Mutex::new(FakeClock::new(1_000)));
    let mut limiter = RateLimiter::new(2.0, 1.0, clock.clone());

    assert!(limiter.allow("tenant:free:u1"));
    assert!(limiter.allow("tenant:free:u1"));
    assert!(!limiter.allow("tenant:free:u1"));

    clock.lock().unwrap().advance_ms(1_000);
    assert!(limiter.allow("tenant:free:u1"));
    assert!(!limiter.allow("tenant:free:u1"));
}
