use sample_concurrency_bug::ledger::Ledger;

#[test]
fn single_transfer_updates_both_accounts() {
    let ledger = Ledger::new([(1, 1000), (2, 500)]);
    ledger.transfer(1, 2, 250).unwrap();
    assert_eq!(ledger.balance(1), Some(750));
    assert_eq!(ledger.balance(2), Some(750));
}

#[test]
fn insufficient_funds_leaves_balances_unchanged() {
    let ledger = Ledger::new([(1, 100), (2, 500)]);
    assert!(ledger.transfer(1, 2, 200).is_err());
    assert_eq!(ledger.balance(1), Some(100));
    assert_eq!(ledger.balance(2), Some(500));
}
