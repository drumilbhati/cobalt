package limiter_test

import (
	"testing"

	limiter "cobalt.local/ratelimiter/src"
)

func TestCheckReturnsRemainingAndAtomicRetryAfter(t *testing.T) {
	clock := limiter.NewFakeClock(0)
	rl := limiter.NewRateLimiter(5, 2, clock)

	d1, err := rl.Check("k1", 3)
	if err != nil || !d1.Allowed || d1.Remaining != 2 || d1.RetryAfterMs != 0 {
		t.Fatalf("unexpected d1: %+v err=%v", d1, err)
	}

	d2, err := rl.Check("k1", 4)
	if err != nil || d2.Allowed || d2.Remaining != 2 || d2.RetryAfterMs != 1000 {
		t.Fatalf("unexpected d2: %+v err=%v", d2, err)
	}

	d3, err := rl.Check("k1", 2)
	if err != nil || !d3.Allowed || d3.Remaining != 0 || d3.RetryAfterMs != 0 {
		t.Fatalf("unexpected d3: %+v err=%v", d3, err)
	}
}

func TestSetTierLongestPrefixAndReset(t *testing.T) {
	clock := limiter.NewFakeClock(0)
	rl := limiter.NewRateLimiter(2, 1, clock)

	rl.SetTier("tenant:", limiter.QuotaConfig{Capacity: 5, RefillPerSecond: 1})
	rl.SetTier("tenant:enterprise:", limiter.QuotaConfig{Capacity: 10, RefillPerSecond: 5})

	d1, err := rl.Check("tenant:enterprise:acme", 8)
	if err != nil || !d1.Allowed {
		t.Fatalf("expected enterprise tier allowance, got %+v err=%v", d1, err)
	}
	d2, _ := rl.Check("tenant:enterprise:acme", 8)
	if d2.Allowed {
		t.Fatal("expected second request exceeding capacity to be denied")
	}

	rl.Reset("tenant:enterprise:acme")
	d3, _ := rl.Check("tenant:enterprise:acme", 8)
	if !d3.Allowed {
		t.Fatal("expected request after reset to succeed")
	}
}
