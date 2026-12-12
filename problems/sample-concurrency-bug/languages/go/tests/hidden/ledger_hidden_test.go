package ledger_test

import (
	"testing"
	"time"

	ledger "cobalt.local/ledger/src"
)

func TestOppositeDirectionConcurrentTransfersDoNotDeadlock(t *testing.T) {
	l := ledger.NewLedger(map[uint64]int64{1: 100000, 2: 100000})
	done := make(chan struct{}, 2)

	go func() {
		for i := 0; i < 200; i++ {
			if err := l.Transfer(1, 2, 1); err != nil {
				return
			}
		}
		done <- struct{}{}
	}()

	go func() {
		for i := 0; i < 200; i++ {
			if err := l.Transfer(2, 1, 1); err != nil {
				return
			}
		}
		done <- struct{}{}
	}()

	timeout := time.After(3 * time.Second)
	for i := 0; i < 2; i++ {
		select {
		case <-done:
		case <-timeout:
			t.Fatal("deadlock detected under opposite-direction concurrent transfers")
		}
	}

	b1, _ := l.Balance(1)
	b2, _ := l.Balance(2)
	if b1 != 100000 || b2 != 100000 {
		t.Fatalf("unexpected balances: b1=%d b2=%d", b1, b2)
	}
}
