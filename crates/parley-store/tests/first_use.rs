use parley_store::history::HistoryStore;
use std::{process::Command, sync::Barrier, thread};

const CHILD: &str = "PARLEY_STORE_FIRST_USE_CHILD";

#[test]
fn concurrent_ephemeral_stores_work_on_first_use() {
    if std::env::var_os(CHILD).is_none() {
        // Each process must start without any earlier SQLCipher use. These are
        // independent cold starts, not retries: every invocation must succeed.
        for cold_start in 0..128 {
            let output = Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "concurrent_ephemeral_stores_work_on_first_use",
                    "--nocapture",
                ])
                .env(CHILD, "1")
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "cold start {cold_start} failed:\n{}\n{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
        }
        return;
    }

    let start = Barrier::new(8);
    let stores = thread::scope(|scope| {
        let handles: Vec<_> = (0..8)
            .map(|index| {
                let start = &start;
                scope.spawn(move || {
                    start.wait();
                    // Exercise arrivals during bootstrap as well as callers
                    // that entered SQLite before the initializer acquired it.
                    thread::sleep(std::time::Duration::from_micros((index % 8) * 50));
                    HistoryStore::ephemeral("KEYCHAIN_UNAVAILABLE")
                })
            })
            .collect();
        handles
            .into_iter()
            .map(|handle| handle.join().unwrap())
            .collect::<Vec<_>>()
    });
    let errors: Vec<_> = stores
        .iter()
        .filter_map(|store| store.as_ref().err())
        .collect();
    assert!(
        errors.is_empty(),
        "concurrent cold-start errors: {errors:?}"
    );
    for store in stores {
        let store = store.unwrap();
        assert_eq!(store.status().mode, "ephemeral");
        assert_eq!(store.status().reason, Some("KEYCHAIN_UNAVAILABLE"));
        store.begin("session", 1, "[\"en\"]", "vi").unwrap();
        assert!(store.segments("session").unwrap().is_empty());
        store.end("session", 2).unwrap();
    }
}
