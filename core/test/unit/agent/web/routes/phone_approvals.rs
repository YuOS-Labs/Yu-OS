use super::*;

#[tokio::test]
async fn enrollment_requires_integer_version_two_before_broker_call() {
    for version in [
        None,
        Some(Value::Null),
        Some(json!(1)),
        Some(json!(3)),
        Some(json!("2")),
        Some(json!(2.0)),
        Some(json!(true)),
    ] {
        let mut body = json!({"name":"Test phone","public_key":"invalid","method":"face"});
        if let Some(version) = version {
            body["code_version"] = version;
        }
        let (status, Json(error)) = enroll(Json(body)).await.unwrap_err();
        assert_eq!(status, StatusCode::UPGRADE_REQUIRED);
        assert_eq!(
            error,
            json!({"code":"version_mismatch","error":"请更新手机上的 Yu"})
        );
    }
}

#[test]
fn rejected_enrollment_keeps_bad_request_and_gets_a_code() {
    let (status, Json(error)) = enrollment_error((
        StatusCode::BAD_REQUEST,
        Json(json!({"error":"invalid public key"})),
    ));
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(
        error,
        json!({"error":"invalid public key","code":"invalid_enrollment"})
    );
}
