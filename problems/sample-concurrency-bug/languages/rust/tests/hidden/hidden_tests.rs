use std::sync::{mpsc, Arc};
use std::thread;
use std::time::Duration;

use sample_concurrency_bug::ledger::Ledger;

#[test]
fn opposite_direction_concurrent_transfers_do_not_deadlock() {
    let ledger = Arc::new(Ledger::new([(1, 100_000), (2, 100_000)]));
    let (done_tx, done_rx) = mpsc::channel();

    let l1 = ledger.clone();
    let tx1 = done_tx.clone();
    thread::spawn(move || {
        for _ in 0..200 {
            l1.transfer(1, 2, 1).unwrap();
        }
        let _ = tx1.send(());
    });

    let l2 = ledger.clone();
    thread::spawn(move || {
        for _ in 0..200 {
            l2.transfer(2, 1, 1).unwrap();
        }
        let _ = done_tx.send(());
    });

    for _ in 0..2 {
        done_rx
            .recv_timeout(Duration::from_secs(3))
            .expect("deadlock detected under opposite-direction concurrent transfers");
    }

    assert_eq!(ledger.balance(1), Some(100_000));
    assert_eq!(ledger.balance(2), Some(100_000));
}
