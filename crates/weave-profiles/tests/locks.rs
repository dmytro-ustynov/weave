use std::fs;
use std::process::Command;
use std::sync::Barrier;

use serde_json::{Value, json};
use weave_profiles::{Holder, LockContext, Process, ProfileError, ProfileStore};

fn store() -> (tempfile::TempDir, ProfileStore) {
    let tmp = tempfile::tempdir().unwrap();
    let store = ProfileStore::new(tmp.path());
    store
        .create(&serde_json::from_value(json!({"id":"shop"})).unwrap())
        .unwrap();
    (tmp, store)
}

#[test]
fn live_owner_explains_conflicts_and_releases() {
    let (tmp, store) = store();
    let path = tmp.path().join("shop/.lock");
    let context = LockContext {
        process: Process::McpStdio,
        client: "MCP",
    };
    let held = store
        .lock_for("shop", context, Holder::Run, "run-123", Some("Orders"))
        .unwrap();
    let bytes = fs::read(&path).unwrap();
    let record: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(record["pid"], std::process::id());
    assert_eq!(record["process"], "mcp-stdio");
    assert_eq!(record["holder"], "run");
    assert_eq!(record["id"], "run-123");
    assert_eq!(record["scenario"], "Orders");
    assert_eq!(record["client"], "MCP");
    assert!(chrono::DateTime::parse_from_rfc3339(record["startedAt"].as_str().unwrap()).is_ok());
    let message = store.lock("shop").unwrap_err().to_string();
    assert!(
        message.contains("profile 'shop' is used by run run-123 (Orders), started"),
        "{message}"
    );
    assert!(message.contains("by MCP"));
    assert_eq!(fs::read(&path).unwrap(), bytes);
    drop(held);
    assert!(!path.exists());
    assert!(!tmp.path().join("shop/.lock.guard").exists());

    // Even without an OS lock, a record with a live PID must be kept.
    for contents in [bytes, format!("{}\n", std::process::id()).into_bytes()] {
        fs::write(&path, &contents).unwrap();
        assert!(matches!(store.lock("shop"), Err(ProfileError::Locked(..))));
        assert_eq!(fs::read(&path).unwrap(), contents);
    }
}

#[test]
fn malformed_records_are_replaced_and_drop_checks_ownership() {
    let (tmp, store) = store();
    let path = tmp.path().join("shop/.lock");
    for bad in ["", "{broken", "0", "{}"] {
        fs::write(&path, bad).unwrap();
        let held = store.lock("shop").unwrap();
        let record: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert_eq!(record["process"], "cli");
        drop(held);
        assert!(!path.exists());
    }
    #[cfg(unix)]
    {
        let held = store.lock("shop").unwrap();
        // An advisory OS lock still wins if the record is damaged in place.
        fs::write(&path, "{").unwrap();
        assert!(matches!(store.lock("shop"), Err(ProfileError::Locked(..))));
        assert_eq!(fs::read_to_string(&path).unwrap(), "{");
        fs::remove_file(&path).unwrap();
        let next = store.lock("shop").unwrap();
        drop(held);
        assert!(path.exists());
        drop(next);
    }
}

#[cfg(unix)]
#[test]
fn uncheckable_pid_is_preserved() {
    let (tmp, store) = store();
    let path = tmp.path().join("shop/.lock");
    fs::write(&path, u32::MAX.to_string()).unwrap();
    let error = store.lock("shop").unwrap_err();
    assert!(error.to_string().contains("could not verify PID"));
    assert_eq!(fs::read_to_string(path).unwrap(), u32::MAX.to_string());
}

#[test]
fn crash_recovery() {
    const ROOT: &str = "WEAVE_LOCK_TEST_ROOT";
    if let Some(root) = std::env::var_os(ROOT) {
        let child = ProfileStore::new(root);
        let _held = child.lock("shop").unwrap();
        // Simulate a crash: the OS closes handles but Drop never runs.
        std::process::exit(0);
    }
    let (tmp, store) = store();
    let path = tmp.path().join("shop/.lock");
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "crash_recovery"])
        .env(ROOT, tmp.path())
        .spawn()
        .unwrap();
    let pid = child.id();
    assert!(child.wait().unwrap().success());
    let record: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert_eq!(record["pid"], pid);

    // All threads race to reclaim one stale file. Keep successful handles
    // until the last contender completes so two successes would be a bug.
    let gate = Barrier::new(8);
    let locks = std::thread::scope(|scope| {
        let threads: Vec<_> = (0..8)
            .map(|_| {
                scope.spawn(|| {
                    gate.wait();
                    store.lock("shop")
                })
            })
            .collect();
        threads
            .into_iter()
            .map(|t| t.join().unwrap())
            .collect::<Vec<_>>()
    });
    assert_eq!(locks.iter().filter(|l| l.is_ok()).count(), 1, "{locks:?}");
    assert!(
        locks
            .iter()
            .all(|l| matches!(l, Ok(_) | Err(ProfileError::Locked(..))))
    );
    drop(locks);
    assert!(!path.exists());

    fs::write(&path, format!("{pid}\n")).unwrap();
    let _recovered = store.lock("shop").unwrap();
}
