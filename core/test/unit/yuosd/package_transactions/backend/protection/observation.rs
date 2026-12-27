use super::observe_once;
use std::cell::Cell;

#[tokio::test]
async fn observation_quiet_until_change() {
    let count = Cell::new(0);
    let mut seen = None;
    for (sample, expected) in [(1, 1), (1, 1), (2, 2), (2, 2), (1, 3)] {
        observe_once(
            &mut seen,
            || Ok(sample),
            || async {
                count.set(count.get() + 1);
                Ok(())
            },
        )
        .await
        .unwrap();
        assert_eq!(seen, Some(sample));
        assert_eq!(count.get(), expected);
    }
}

#[tokio::test]
async fn observation_retries_failed_refresh() {
    let mut seen = Some(1);
    let count = Cell::new(0);
    let error = observe_once(
        &mut seen,
        || Ok(2),
        || async {
            count.set(count.get() + 1);
            Err("private lock or save error".to_owned())
        },
    )
    .await
    .unwrap_err();
    assert!(!error.is_empty() && !error.contains("private"));
    assert_eq!(seen, None);
    assert_eq!(count.get(), 1);
    // A failed save may have changed the profile even if the package state reverts.
    observe_once(
        &mut seen,
        || Ok(1),
        || async {
            count.set(count.get() + 1);
            Ok(())
        },
    )
    .await
    .unwrap();
    assert_eq!(count.get(), 2);
    assert_eq!(seen, Some(1));
}

#[tokio::test]
async fn observation_drift_needs_another_pass() {
    let mut seen = Some(1);
    let value = Cell::new(2);
    let calls = Cell::new(0);
    let result = observe_once(
        &mut seen,
        || Ok(value.get()),
        || async {
            calls.set(calls.get() + 1);
            value.set(3);
            Ok(())
        },
    )
    .await;
    assert!(result.is_err());
    assert_eq!(seen, None);
    assert_eq!(calls.get(), 1);
    observe_once(
        &mut seen,
        || Ok(value.get()),
        || async {
            calls.set(calls.get() + 1);
            Ok(())
        },
    )
    .await
    .unwrap();
    assert_eq!(seen, Some(3));
    assert_eq!(calls.get(), 2);
}

#[tokio::test]
async fn observation_sample_errors_do_not_confirm_state() {
    for fail_at in [0, 1] {
        let mut seen = Some(1);
        let samples = Cell::new(0);
        let calls = Cell::new(0);
        let err = observe_once(
            &mut seen,
            || {
                let i = samples.get();
                samples.set(i + 1);
                if i == fail_at {
                    Err("private path".to_owned())
                } else {
                    Ok(2)
                }
            },
            || async {
                calls.set(calls.get() + 1);
                Ok(())
            },
        )
        .await
        .unwrap_err();
        assert!(!err.is_empty() && !err.contains("private"));
        assert_eq!(calls.get(), fail_at);
        assert_eq!(seen, None);
    }
}
