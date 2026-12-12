use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use crate::clock::Clock;

#[derive(Debug, Clone, Copy)]
pub struct QuotaConfig {
    pub capacity: f64,
    pub refill_per_second: f64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RateLimitDecision {
    pub allowed: bool,
    pub remaining: f64,
    pub retry_after_ms: u64,
}

struct BucketState {
    tokens: f64,
    last_refill_ms: u64,
}

pub struct RateLimiter<C: Clock> {
    default_quota: QuotaConfig,
    clock: Arc<Mutex<C>>,
    buckets: HashMap<String, BucketState>,
}

impl<C: Clock> RateLimiter<C> {
    pub fn new(capacity: f64, refill_per_second: f64, clock: Arc<Mutex<C>>) -> Self {
        Self {
            default_quota: QuotaConfig {
                capacity,
                refill_per_second,
            },
            clock,
            buckets: HashMap::new(),
        }
    }

    /// Legacy contract — must remain backward-compatible for all existing callers.
    pub fn allow(&mut self, key: &str) -> bool {
        let now = self.clock.lock().unwrap().now_ms();
        let quota = self.default_quota;
        let bucket = Self::refill(&mut self.buckets, key, now, quota);
        if bucket.tokens < 1.0 {
            return false;
        }
        bucket.tokens -= 1.0;
        true
    }

    // TODO: Implement set_tier, check, and reset.
    pub fn set_tier(&mut self, _prefix: &str, _quota: QuotaConfig) {
        unimplemented!("Not implemented: set_tier")
    }

    pub fn check(&mut self, _key: &str, _cost: f64) -> Result<RateLimitDecision, &'static str> {
        unimplemented!("Not implemented: check")
    }

    pub fn reset(&mut self, _key: &str) {
        unimplemented!("Not implemented: reset")
    }

    fn refill<'a>(
        buckets: &'a mut HashMap<String, BucketState>,
        key: &str,
        now_ms: u64,
        quota: QuotaConfig,
    ) -> &'a mut BucketState {
        let bucket = buckets.entry(key.to_string()).or_insert(BucketState {
            tokens: quota.capacity,
            last_refill_ms: now_ms,
        });
        let elapsed_sec = now_ms.saturating_sub(bucket.last_refill_ms) as f64 / 1000.0;
        bucket.tokens = (bucket.tokens + elapsed_sec * quota.refill_per_second).min(quota.capacity);
        bucket.last_refill_ms = now_ms;
        bucket
    }
}
