class AsyncMutex {
  private locked = false;
  private waiters: Array<() => void> = [];

  async lock(): Promise<() => void> {
    if (!this.locked) {
      this.locked = true;
      return () => this.unlock();
    }
    await new Promise<void>((resolve) => {
      this.waiters.push(resolve);
    });
    return () => this.unlock();
  }

  private unlock(): void {
    const next = this.waiters.shift();
    if (next) {
      next();
    } else {
      this.locked = false;
    }
  }
}

interface AccountState {
  mutex: AsyncMutex;
  balance: number;
}

export class Ledger {
  private readonly accounts: Map<number, AccountState>;

  constructor(initialBalances: Array<[number, number]>) {
    this.accounts = new Map();
    for (const [id, balance] of initialBalances) {
      this.accounts.set(id, { mutex: new AsyncMutex(), balance });
    }
  }

  balance(accountId: number): number | undefined {
    return this.accounts.get(accountId)?.balance;
  }

  /**
   * BUG: Acquires locks in caller-specified `(from, to)` order, causing a
   * classic AB-BA deadlock under concurrent opposite-direction async transfers.
   */
  async transfer(from: number, to: number, amount: number): Promise<void> {
    if (from === to) {
      return;
    }
    const src = this.accounts.get(from);
    const dst = this.accounts.get(to);
    if (!src || !dst) {
      throw new Error("unknown account");
    }

    const releaseSrc = await src.mutex.lock();
    await new Promise<void>((resolve) => setTimeout(resolve, 1));
    const releaseDst = await dst.mutex.lock();

    try {
      if (src.balance < amount) {
        throw new Error("insufficient funds");
      }
      src.balance -= amount;
      dst.balance += amount;
    } finally {
      releaseDst();
      releaseSrc();
    }
  }
}
