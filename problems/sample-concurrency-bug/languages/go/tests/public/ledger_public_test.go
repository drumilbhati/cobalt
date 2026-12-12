package ledger_test

import (
	"testing"

	ledger "cobalt.local/ledger/src"
)

func TestSingleTransferUpdatesBothAccounts(t *testing.T) {
	l := ledger.NewLedger(map[uint64]int64{1: 1000, 2: 500})
	if err := l.Transfer(1, 2, 250); err != nil {
		t.Fatalf("unexpected error: %v", err)
	}
	b1, _ := l.Balance(1)
	b2, _ := l.Balance(2)
	if b1 != 750 || b2 != 750 {
		t.Fatalf("unexpected balances: b1=%d b2=%d", b1, b2)
	}
}

func TestInsufficientFundsLeavesBalancesUnchanged(t *testing.T) {
	l := ledger.NewLedger(map[uint64]int64{1: 100, 2: 500})
	if err := l.Transfer(1, 2, 200); err == nil {
		t.Fatalf("expected insufficient funds error")
	}
	b1, _ := l.Balance(1)
	b2, _ := l.Balance(2)
	if b1 != 100 || b2 != 500 {
		t.Fatalf("unexpected balances: b1=%d b2=%d", b1, b2)
	}
}
