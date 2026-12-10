//! Spike 2 Crash-Recovery Worker Binary.
//!
//! Opens a shared SQLite WAL database, acquires a due DraftDelivery lease,
//! durably advances the row through `leased -> uploading -> submitting`, prints
//! `SUBMITTING:<delivery_id>` to stdout, and then blocks indefinitely so the
//! Spike 2 test harness can abruptly terminate it with OS `kill()` /
//! `TerminateProcess` mid-flight without graceful cleanup.

use std::io::Write;
use std::path::PathBuf;

use account_control_core::data_dir::DataDirLock;
use account_control_core::domain::DraftDeliveryStatus;
use account_control_core::store::Store;
use account_control_core::vault::SecretVault;
use chrono::Utc;

fn main() {
    let mut args = std::env::args().skip(1);
    let db_path = PathBuf::from(args.next().expect("usage: spike2-crash-worker <db_path>"));
    let vault = SecretVault::from_env().expect("ACCOUNT_CONTROL_MASTER_KEY required");
    let data_dir_lock = DataDirLock::acquire(db_path.parent().expect("database directory"))
        .expect("lock test data directory");
    let store = Store::open(&db_path, vault)
        .expect("open WAL store")
        .with_data_dir_lock(data_dir_lock);

    let now = Utc::now();
    let leased = store
        .acquire_due_delivery_leases(now, "spike2-child-worker", 180, 4, 10)
        .expect("acquire lease");
    let delivery = leased.into_iter().next().expect("expected 1 due delivery");

    store
        .transition_delivery(
            &delivery.id,
            DraftDeliveryStatus::Uploading,
            None,
            false,
            false,
            None,
            None,
            false,
            Utc::now(),
        )
        .expect("transition to uploading");

    store
        .transition_delivery(
            &delivery.id,
            DraftDeliveryStatus::Submitting,
            None,
            true,
            false,
            None,
            None,
            false,
            Utc::now(),
        )
        .expect("transition to submitting");

    println!("SUBMITTING:{}", delivery.id);
    std::io::stdout().flush().expect("flush stdout");

    // Hold open indefinitely until parent kills this process ungracefully.
    loop {
        std::thread::sleep(std::time::Duration::from_secs(60));
    }
}
