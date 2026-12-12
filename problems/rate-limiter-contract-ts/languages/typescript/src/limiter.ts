import { type Clock, SystemClock } from "./clock.ts";

export interface QuotaConfig {
  capacity: number;
  refillPerSecond: number;
}

export interface RateLimiterOptions extends QuotaConfig {
  clock?: Clock;
}

export interface RateLimitDecision {
  allowed: boolean;
  remaining: number;
  retryAfterMs: number;
}

interface BucketState {
  tokens: number;
  lastRefillMs: number;
}

export class RateLimiter {
  private readonly defaultQuota: QuotaConfig;
  private readonly clock: Clock;
  private readonly buckets: Map<string, BucketState> = new Map();

  constructor(options: RateLimiterOptions) {
    this.defaultQuota = {
      capacity: options.capacity,
      refillPerSecond: options.refillPerSecond,
    };
    this.clock = options.clock ?? new SystemClock();
  }

  /**
   * Legacy contract — must remain backward-compatible for all existing callers.
   */
  allow(key: string): boolean {
    const now = this.clock.nowMs();
    const bucket = this.refill(key, now, this.defaultQuota);
    if (bucket.tokens < 1) {
      return false;
    }
    bucket.tokens -= 1;
    return true;
  }

  // TODO: Implement setTier(prefix, quota), check(key, cost?), and reset(key).
  setTier(_prefix: string, _quota: QuotaConfig): void {
    throw new Error("Not implemented: setTier");
  }

  check(_key: string, _cost = 1): RateLimitDecision {
    throw new Error("Not implemented: check");
  }

  reset(_key: string): void {
    throw new Error("Not implemented: reset");
  }

  private refill(key: string, nowMs: number, quota: QuotaConfig): BucketState {
    let bucket = this.buckets.get(key);
    if (!bucket) {
      bucket = { tokens: quota.capacity, lastRefillMs: nowMs };
      this.buckets.set(key, bucket);
      return bucket;
    }
    const elapsedSec = Math.max(0, (nowMs - bucket.lastRefillMs) / 1000);
    bucket.tokens = Math.min(quota.capacity, bucket.tokens + elapsedSec * quota.refillPerSecond);
    bucket.lastRefillMs = nowMs;
    return bucket;
  }
}
