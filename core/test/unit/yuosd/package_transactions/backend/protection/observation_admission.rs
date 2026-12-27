use crate::yuosd::app_store::{self, try_component_check, try_package_request};

static SERIAL: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

#[tokio::test]
async fn observation_recovery_admission_precedes_gui_dispatch() {
    use crate::yuosd::package_transactions::admit_recovery;
    use crate::yuosd::protocol::BrokerErrorKind;

    let _serial = SERIAL.lock().await;
    let background = try_component_check().unwrap();
    assert!(
        admit_recovery(true).unwrap().is_none(),
        "active records need only a status reply"
    );
    let refusal = admit_recovery(false)
        .err()
        .expect("inactive recovery must not be queued");
    assert_eq!(refusal.kind, BrokerErrorKind::Unavailable);
    assert!(app_store::is_component_check_refusal(
        refusal.kind.code(),
        refusal.data.as_ref()
    ));
    drop(background);

    let admitted = admit_recovery(false)
        .unwrap()
        .expect("admission for detached recovery");
    assert!(try_component_check().is_err());
    let (release, wait) = tokio::sync::oneshot::channel();
    let task = tokio::spawn(async move {
        let _admission = admitted;
        let _ = wait.await;
    });
    assert!(try_component_check().is_err());
    release.send(()).unwrap();
    task.await.unwrap();
    assert!(try_component_check().is_ok());
}

#[tokio::test]
async fn observation_busy_survives_typed_response_only_for_package_refusals() {
    use crate::yuosd::protocol::{BrokerError, BrokerErrorKind, RequestId, Response};
    use crate::yuosd::routes::ErrorPolicy;
    use app_store::{admit_package_request, is_component_check_refusal, refused_before_spend};

    let _serial = SERIAL.lock().await;
    let _background = try_component_check().unwrap();
    let busy = admit_package_request()
        .err()
        .expect("check holds admission");
    let error = BrokerError::from(busy);
    assert_eq!(error.kind, BrokerErrorKind::Unavailable);
    assert_eq!(error.audit_class, Some("component_check_busy"));
    let refusal = Err(error.clone());
    for route in [
        "system.package.install",
        "system.package.control",
        "system.package.restore",
    ] {
        assert!(refused_before_spend(route, &refusal));
        assert!(!refused_before_spend(route, &Ok(serde_json::Value::Null)));
        let ordinary = BrokerError::unavailable(error.message.clone());
        assert!(!refused_before_spend(route, &Err(ordinary)));
        let mut unclassified = error.clone();
        unclassified.audit_class = None;
        assert!(!refused_before_spend(route, &Err(unclassified)));
    }
    assert!(!refused_before_spend("system.package.status", &refusal));

    let reply = ErrorPolicy::Typed.response(RequestId::generate(), error);
    let bytes = serde_json::to_vec(&reply).unwrap();
    let decoded: Response = serde_json::from_slice(&bytes).unwrap();
    assert!(!decoded.ok && decoded.result.is_none());
    let body = decoded.error.unwrap();
    assert!(body.audit_class.is_none());
    assert_eq!(body.code, "unavailable");
    assert!(is_component_check_refusal(&body.code, body.data.as_ref()));
    assert!(!is_component_check_refusal(
        "execution_failed",
        body.data.as_ref()
    ));
    assert!(!is_component_check_refusal(&body.code, None));
    for invalid in [
        serde_json::json!({"reason":"component_check_busy","started":true}),
        serde_json::json!({"reason":"component_check_busy"}),
        serde_json::json!({"reason":"component_check_busy","started":false,"extra":1}),
    ] {
        assert!(!is_component_check_refusal(&body.code, Some(&invalid)));
    }
}

#[tokio::test]
async fn observation_background_first_returns_busy() {
    let _serial = SERIAL.lock().await;
    // Replace the real dpkg work with the same in-process locks, held until after the
    // request has returned. No package system or timer is involved.
    let check = try_component_check().ok().expect("idle observer");
    let publication = app_store::PUBLICATION.try_lock().unwrap();
    let transaction = app_store::apt::TRANSACTION.try_lock().unwrap();
    assert!(try_component_check().is_err());
    let busy = try_package_request().err().expect("must not queue");
    assert!(!busy.is_empty() && !busy.contains('/'));
    drop(transaction);
    drop(publication);
    assert!(try_package_request().is_err());
    drop(check);
    assert!(try_package_request().is_ok());
}

#[tokio::test]
async fn observation_foreground_first_defers_check() {
    let _serial = SERIAL.lock().await;
    // Check cannot slip in between admission and the actual lock, including the
    // gap when a controller drains providers before reacquiring the APT lock.
    let first = try_package_request().ok().expect("first foreground");
    assert!(try_component_check().is_err());
    let transaction = app_store::apt::TRANSACTION.try_lock().unwrap();
    let second = try_package_request()
        .ok()
        .expect("ordinary request can queue");
    drop(transaction);
    drop(first);
    assert!(try_component_check().is_err());
    let next = app_store::apt::TRANSACTION.try_lock().unwrap();
    drop(next);
    drop(second);
    assert!(try_component_check().is_ok());
}

#[tokio::test]
async fn observation_cancellation_releases_admission() {
    let _serial = SERIAL.lock().await;
    for background in [false, true] {
        let (entered, ready) = tokio::sync::oneshot::channel();
        let task = tokio::spawn(async move {
            if background {
                let _guard = try_component_check().ok().unwrap();
                entered.send(()).unwrap();
                std::future::pending::<()>().await;
            } else {
                let _guard = try_package_request().ok().unwrap();
                entered.send(()).unwrap();
                std::future::pending::<()>().await;
            }
        });
        ready.await.unwrap();
        assert!(try_component_check().is_err());
        assert_eq!(try_package_request().is_err(), background);
        task.abort();
        assert!(task.await.unwrap_err().is_cancelled());
        assert!(try_component_check().is_ok());
        assert!(try_package_request().is_ok());
    }
}
