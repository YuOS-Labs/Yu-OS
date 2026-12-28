use super::*;
use crate::agent::tools::mcp::client::McpClient;
use crate::agent::tools::mcp::transport::in_memory_pair;

const NATIVE: &str = "fixture-notes";

/// The process of a native service that ignores its closed input, as a real one may.
fn native_runtime() -> NativeServiceRuntime {
    let (client, _server) = in_memory_pair();
    NativeServiceRuntime {
        child: tokio::process::Command::new("sleep")
            .arg("600")
            .stdin(std::process::Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .unwrap(),
        client: McpClient::new(client),
        package: PackageRef {
            kind: crate::provenance::PackageKind::App,
            id: NATIVE.into(),
            content_digest: "0".repeat(64),
            publisher_key_id: None,
            tier: "system".into(),
            developer_path: None,
            system_desktop: None,
        },
        language: None,
    }
}

fn native_slot() -> NativeServiceSlot {
    let mut slot = NativeServiceSlot::new(McpLifecycle::AlwaysOn);
    slot.runtime = Some(native_runtime());
    slot
}

fn pid(slot: &NativeServiceSlot) -> u32 {
    slot.runtime.as_ref().unwrap().child.id().unwrap()
}

fn exists(pid: u32) -> bool {
    std::path::Path::new(&format!("/proc/{pid}")).exists()
}

/// Ends the child behind the back of its handle. Its exit can then never be confirmed.
fn lose_exit(slot: &NativeServiceSlot) {
    let pid = pid(slot) as i32;
    let mut status = 0;
    unsafe {
        assert_eq!(libc::kill(pid, libc::SIGKILL), 0);
        assert_eq!(libc::waitpid(pid, &mut status, 0), pid);
    }
}

fn manager() -> Arc<AppServiceManager> {
    let _lock = crate::test_env::lock_env();
    let data = tempfile::tempdir().unwrap();
    let _data = crate::test_env::TestEnvVarGuard::set("YUOS_DATA_DIR", data.path());
    let _group = crate::test_env::TestEnvVarGuard::set("YUOS_EXTENSION_EXEC_GROUP", "daemon");
    AppServiceManager::new(
        BrokerContext::new(
            DaemonState::new().unwrap(),
            crate::yuosd::transport::limits::Admission::new(Default::default()),
            data.path().join("yuosd.sock"),
        )
        .unwrap(),
    )
}

fn key(owner_uid: u32, app_id: &str) -> ServiceKey {
    ServiceKey {
        owner_uid,
        app_id: app_id.into(),
    }
}

async fn insert_native(
    manager: &AppServiceManager,
    owner: u32,
    app: &str,
    slot: NativeServiceSlot,
) -> Arc<AsyncMutex<NativeServiceSlot>> {
    let slot = Arc::new(AsyncMutex::new(slot));
    manager
        .native_slots
        .lock()
        .await
        .insert(key(owner, app), slot.clone());
    slot
}

#[tokio::test]
async fn native_retirement_confirms_the_exit() {
    let mut slot = native_slot();
    let pid = pid(&slot);
    assert!(exists(pid));
    slot.retire().await.unwrap();
    assert!(slot.runtime.is_none());
    assert!(!exists(pid));
    // Nothing left to stop.
    slot.retire().await.unwrap();
    // A service that ended by itself.
    slot.runtime = Some(native_runtime());
    slot.runtime.as_mut().unwrap().child.kill().await.unwrap();
    slot.retire().await.unwrap();
    assert!(slot.runtime.is_none());
}

#[tokio::test]
async fn native_retirement_keeps_a_service_whose_exit_is_unconfirmed() {
    let mut slot = native_slot();
    lose_exit(&slot);
    for _ in 0..2 {
        assert!(slot.retire().await.is_err());
        assert!(slot.runtime.is_some());
        assert!(slot.retiring);
    }
}

#[tokio::test]
async fn native_retirement_can_be_cancelled_and_repeated() {
    use futures_util::FutureExt;
    let mut cancelled = 0;
    for _ in 0..200 {
        let mut slot = native_slot();
        let pid = pid(&slot);
        // Polls once, so the process has rarely ended yet, and then drops the wait.
        if slot.retire().now_or_never().is_none() {
            cancelled += 1;
            assert!(slot.runtime.is_some());
            assert!(slot.retiring);
        }
        slot.retire().await.unwrap();
        assert!(slot.runtime.is_none());
        assert!(!slot.retiring);
        assert!(!exists(pid));
        if cancelled == 20 {
            return;
        }
    }
    assert!(cancelled > 0, "no stop was ever cancelled");
}

#[tokio::test]
async fn retiring_an_app_reports_a_native_service_that_was_not_stopped() {
    let manager = manager();
    let mut slots = Vec::new();
    for owner in 1000..1004 {
        slots.push(insert_native(&manager, owner, NATIVE, native_slot()).await);
    }
    let unrelated = insert_native(&manager, 1000, "fixture-mail", native_slot()).await;

    // Each in turn, because the order of the table is not known.
    for lost in 0..slots.len() {
        for slot in &slots {
            *slot.lock().await = native_slot();
        }
        lose_exit(&*slots[lost].lock().await);
        let deadline = Instant::now() + Duration::from_secs(10);
        assert!(manager.retire_app(NATIVE, deadline).await.is_err());
        // One failure does not leave the App running for everyone else.
        for (index, slot) in slots.iter().enumerate() {
            assert_eq!(slot.lock().await.runtime.is_some(), index == lost);
        }
    }
    assert!(unrelated.lock().await.runtime.is_some());
}

#[tokio::test]
async fn a_native_service_being_stopped_serves_no_call() {
    let package = native_runtime().package;
    let mut slot = NativeServiceSlot::new(McpLifecycle::Lazy);
    assert!(!slot.serves(&package));
    slot.runtime = Some(native_runtime());
    assert!(slot.serves(&package));
    let updated = PackageRef {
        content_digest: "1".repeat(64),
        ..package.clone()
    };
    assert!(!slot.serves(&updated));
    // A stop that was cancelled: the process may still answer, but must not be asked.
    slot.retiring = true;
    assert!(!slot.serves(&package));
    assert!(exists(pid(&slot)));

    slot.retire().await.unwrap();
    assert!(!slot.serves(&package));
    slot.runtime = Some(native_runtime());
    assert!(slot.serves(&package));
    slot.runtime.as_mut().unwrap().child.kill().await.unwrap();
    assert!(!slot.serves(&package));
}

#[tokio::test]
async fn a_delivered_call_is_indeterminate_when_its_service_was_not_stopped() {
    use crate::yuosd::protocol::BrokerErrorKind;
    let failures = || {
        [
            BrokerError::execution("fixture call failed"),
            BrokerError::unavailable("fixture call failed"),
        ]
    };
    for failure in failures() {
        let mut slot = native_slot();
        let kind = failure.kind;
        let error = slot.stop_after_call(failure).await;
        assert_eq!(error.kind, kind);
        assert_eq!(error.message, "fixture call failed");
        assert!(slot.runtime.is_none());
    }
    for failure in failures() {
        let mut slot = native_slot();
        lose_exit(&slot);
        let error = slot.stop_after_call(failure).await;
        // Not a refusal: the call was sent, and nobody knows what it did.
        assert_eq!(error.kind, BrokerErrorKind::Indeterminate);
        assert!(error.message.contains("fixture call failed"));
        assert!(error.message.len() > "fixture call failed".len());
        assert!(slot.runtime.is_some());
    }
}

#[tokio::test]
async fn stopping_every_service_reports_the_one_that_was_not_stopped() {
    let manager = manager();
    let healthy = insert_native(&manager, 1001, NATIVE, native_slot()).await;
    manager.stop_all().await.unwrap();
    assert!(healthy.lock().await.runtime.is_none());

    let slot = native_slot();
    lose_exit(&slot);
    let lost = insert_native(&manager, 1000, NATIVE, slot).await;
    healthy.lock().await.runtime = Some(native_runtime());
    assert!(manager.stop_all().await.is_err());
    assert!(lost.lock().await.runtime.is_some());
    assert!(healthy.lock().await.runtime.is_none());
}

#[tokio::test]
async fn a_busy_service_neither_delays_the_others_nor_counts_as_stopped() {
    let manager = manager();
    let native = insert_native(&manager, 1001, NATIVE, native_slot()).await;
    let hosted = Arc::new(AsyncMutex::new(ServiceSlot::new(McpLifecycle::Lazy)));
    manager
        .slots
        .lock()
        .await
        .insert(key(1000, NATIVE), hosted.clone());
    let deadline = || Instant::now() + Duration::from_secs(1);

    let held = hosted.lock().await;
    assert!(manager.retire_app(NATIVE, deadline()).await.is_err());
    assert!(native.lock().await.runtime.is_none());
    drop(held);
    assert!(
        manager
            .retire_app(NATIVE, deadline())
            .await
            .unwrap()
            .is_empty()
    );

    // Each in turn, because the order of the table is not known.
    let other = insert_native(&manager, 1002, NATIVE, native_slot()).await;
    for (busy, idle) in [(&native, &other), (&other, &native)] {
        *idle.lock().await = native_slot();
        let held = busy.lock().await;
        assert!(manager.retire_app(NATIVE, deadline()).await.is_err());
        assert!(idle.lock().await.runtime.is_none());
        drop(held);
    }
}
