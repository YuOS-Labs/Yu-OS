use super::*;

#[tokio::test]
async fn echo_returns_text() {
    let r = Echo.exec(json!({"text": "hello"})).await;
    assert!(!r.is_error);
    assert_eq!(r.content, "hello");
}

#[tokio::test]
async fn echo_missing_field() {
    let r = Echo.exec(json!({})).await;
    assert!(r.is_error);
    assert!(r.content.contains("text"));
}

#[tokio::test]
async fn now_returns_rfc3339() {
    let r = Now.exec(json!({})).await;
    assert!(!r.is_error);
    let value: serde_json::Value =
        serde_json::from_str(&r.content).expect("expected JSON payload from now");
    let local_time = value["local_time"]
        .as_str()
        .expect("expected local_time string");
    let parsed = chrono::DateTime::parse_from_rfc3339(local_time)
        .unwrap_or_else(|_| panic!("expected RFC3339 local_time, got: {local_time}"));
    assert_eq!(parsed.offset(), chrono::Local::now().offset());
    assert!(value["weekday"].as_str().is_some_and(|w| !w.is_empty()));
}
