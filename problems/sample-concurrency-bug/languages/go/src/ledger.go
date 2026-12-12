package ledger

import (
	"errors"
	"runtime"
	"sync"
)

type account struct {
	mu      sync.Mutex
	balance int64
}

type Ledger struct {
	accounts map[uint64]*account
}

func NewLedger(initial map[uint64]int64) *Ledger {
	accounts := make(map[uint64]*account, len(initial))
	for id, bal := range initial {
		accounts[id] = &account{balance: bal}
	}
	return &Ledger{accounts: accounts}
}

func (l *Ledger) Balance(id uint64) (int64, bool) {
	acc, ok := l.accounts[id]
	if !ok {
		return 0, false
	}
	acc.mu.Lock()
	defer acc.mu.Unlock()
	return acc.balance, true
}

// Transfer moves amount between accounts.
// BUG: Acquires locks in caller-specified `(from, to)` order, causing a
// classic AB-BA deadlock under concurrent opposite-direction transfers.
func (l *Ledger) Transfer(from, to uint64, amount int64) error {
	if from == to {
		return nil
	}
	src, ok := l.accounts[from]
	if !ok {
		return errors.New("unknown source account")
	}
	dst, ok := l.accounts[to]
	if !ok {
		return errors.New("unknown destination account")
	}

	src.mu.Lock()
	runtime.Gosched()
	dst.mu.Lock()
	defer dst.mu.Unlock()
	defer src.mu.Unlock()

	if src.balance < amount {
		return errors.New("insufficient funds")
	}
	src.balance -= amount
	dst.balance += amount
	return nil
}
