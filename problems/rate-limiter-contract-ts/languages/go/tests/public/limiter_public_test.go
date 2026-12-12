package limiter_test

import (
	"testing"

	limiter "cobalt.local/ratelimiter/src"
)

func TestLegacyAllowEnforcesCapacityAndRefills(t *testing.T) {
	clock := limiter.NewFakeClock(1000)
	rl := limiter.NewRateLimiter(2, 1, clock)

	if !rl.Allow("tenant:free:u1") || !rl.Allow("tenant:free:u1") {
		t.Fatal("expected first two allows to succeed")
	}
	if rl.Allow("tenant:free:u1") {
		t.Fatal("expected third allow to fail")
	}

	clock.AdvanceMs(1000)
	if !rl.Allow("tenant:free:u1") {
		t.Fatal("expected allow after refill")
	}
	if rl.Allow("tenant:free:u1") {
		t.Fatal("expected second allow after single-token refill to fail")
	}
}
