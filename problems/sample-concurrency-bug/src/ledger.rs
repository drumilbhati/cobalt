//! Sample problem file illustrating an inconsistent lock-ordering deadlock.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

pub struct Ledger {
    accounts: HashMap<u64, Arc<Mutex<i64>>>,
}

impl Ledger {
    pub fn new(initial_balances: impl IntoIterator<Item = (u64, i64)>) -> Self {
        let accounts = initial_balances
            .into_iter()
            .map(|(id, bal)| (id, Arc::new(Mutex::new(bal))))
            .collect();
        Self { accounts }
    }

    /// BUG: Acquires locks in caller-specified `(from, to)` order, causing a
    /// classic AB-BA deadlock under concurrent opposite-direction transfers.
    pub fn transfer(&self, from: u64, to: u64, amount: i64) -> Result<(), &'static str> {
        if from == to {
            return Ok(());
        }
        let from_lock = self.accounts.get(&from).ok_or("unknown source account")?;
        let to_lock = self.accounts.get(&to).ok_or("unknown destination account")?;

        let mut src = from_lock.lock().unwrap();
        let mut dst = to_lock.lock().unwrap();

        if *src < amount {
            return Err("insufficient funds");
        }
        *src -= amount;
        *dst += amount;
        Ok(())
    }
}
