package limiter

import (
	"errors"
	"math"
)

type QuotaConfig struct {
	Capacity        float64
	RefillPerSecond float64
}

type RateLimitDecision struct {
	Allowed      bool
	Remaining    float64
	RetryAfterMs int64
}

type bucketState struct {
	tokens       float64
	lastRefillMs int64
}

type RateLimiter struct {
	defaultQuota QuotaConfig
	clock        Clock
	buckets      map[string]*bucketState
}

func NewRateLimiter(capacity, refillPerSecond float64, clock Clock) *RateLimiter {
	return &RateLimiter{
		defaultQuota: QuotaConfig{Capacity: capacity, RefillPerSecond: refillPerSecond},
		clock:        clock,
		buckets:      make(map[string]*bucketState),
	}
}

// Allow preserves legacy contract: consumes 1 token under default quota.
func (r *RateLimiter) Allow(key string) bool {
	now := r.clock.NowMs()
	bucket := r.refill(key, now, r.defaultQuota)
	if bucket.tokens < 1.0 {
		return false
	}
	bucket.tokens -= 1.0
	return true
}

// TODO: Implement SetTier, Check, and Reset.
func (r *RateLimiter) SetTier(prefix string, quota QuotaConfig) {}

func (r *RateLimiter) Check(key string, cost float64) (RateLimitDecision, error) {
	return RateLimitDecision{}, errors.New("not implemented: Check")
}

func (r *RateLimiter) Reset(key string) {}

func (r *RateLimiter) refill(key string, nowMs int64, quota QuotaConfig) *bucketState {
	b, ok := r.buckets[key]
	if !ok {
		b = &bucketState{tokens: quota.Capacity, lastRefillMs: nowMs}
		r.buckets[key] = b
		return b
	}
	elapsedSec := math.Max(0, float64(nowMs-b.lastRefillMs)/1000.0)
	b.tokens = math.Min(quota.Capacity, b.tokens+elapsedSec*quota.RefillPerSecond)
	b.lastRefillMs = nowMs
	return b
}
