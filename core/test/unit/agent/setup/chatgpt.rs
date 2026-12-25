use super::*;

#[test]
fn callback_binds_state_and_registration() {
    let redirect = "http://127.0.0.1:8080/auth/callback";
    let check = |query: &str, client: &str| {
        callback(
            &format!("GET /auth/callback?{query} HTTP/1.1"),
            redirect,
            "s",
            client,
        )
    };
    assert!(check("state=s&code=c", NEW).is_err());
    assert!(check("state=t&code=c&client_id=a", NEW).is_err());
    assert!(check("state=s&code=c&client_id=b", "a").is_err());
    assert!(check("state=s&state=s&code=c", "a").is_err());
    assert!(check("error=access_denied&state=s", "a").is_err());
    assert_eq!(
        check("code=c&state=s&client_id=a", NEW).unwrap(),
        ("c".into(), "a".into())
    );
    assert_eq!(check("code=c&state=s", "a").unwrap().1, "a");
}

#[test]
fn identity_alone_does_not_authorize_inference() {
    let mut s = Session {
        access: String::new(),
        expires: 0,
        subject: "a".into(),
        email: None,
        host: "h".into(),
        client: "c".into(),
        refresh: None,
    };
    let mut reply = json!({"access_token":"fake","scope":"openid email","expires_in":3600});
    assert!(install_tokens(&mut s, &reply, true).is_err());
    assert!(!s.valid());
    reply["scope"] = json!(SCOPE);
    install_tokens(&mut s, &reply, true).unwrap();
    assert!(s.valid());
    assert!(verify("invalid", &JwkSet { keys: vec![] }, "a", "b", "").is_err());
}

#[test]
fn catalog_only_offers_visible_models() {
    let list=models(&json!({"models":[{"visibility":"hide","slug":"internal"},{"visibility":"list","slug":"public","display_name":"Public"}]})).unwrap();
    assert_eq!(list, vec![json!({"name":"public","label":"Public"})]);
    assert!(models(&json!({"models":[]})).is_err());
}

/// A disposable issuer key keeps both sides of this test on loopback.
#[tokio::test]
async fn browser_grant_to_plan_inference() {
    use axum::{
        routing::{get, post},
        Json, Router,
    };
    use llm::{construction::HttpTransport, providers::chatgpt::ChatGpt, Provider};
    use std::{
        collections::HashMap,
        process::Command,
        sync::{Arc, Mutex},
    };

    let dir = tempfile::tempdir().unwrap();
    let key = dir.path().join("issuer.pem");
    assert!(Command::new("openssl")
        .args(["genrsa", "-out"])
        .arg(&key)
        .arg("2048")
        .status()
        .unwrap()
        .success());
    let modulus = Command::new("openssl")
        .args(["rsa", "-noout", "-modulus", "-in"])
        .arg(&key)
        .output()
        .unwrap();
    let modulus = String::from_utf8(modulus.stdout).unwrap();
    let n = URL_SAFE_NO_PAD
        .encode(hex::decode(modulus.trim().strip_prefix("Modulus=").unwrap()).unwrap());
    let challenge = Arc::new(Mutex::new(HashMap::<String, String>::new()));
    let auth = challenge.clone();
    let check =
        |headers: &http::HeaderMap| assert_eq!(headers["authorization"], "Bearer offline-grant");
    let app = Router::new()
        .route("/keys", get(move || async move {
            Json(json!({"keys":[{"kid":"offline","kty":"RSA","alg":"RS256","e":"AQAB","n":n}]}))
        }))
        .route("/token", post(move |body:String| async move {
            let form: HashMap<_,_> = url::form_urlencoded::parse(body.as_bytes()).into_owned().collect();
            let query = auth.lock().unwrap();
            assert_eq!(form["client_id"], "issued");
            assert_eq!(form["code"], "test-code");
            assert_eq!(form["redirect_uri"], query["redirect_uri"]);
            assert_eq!(URL_SAFE_NO_PAD.encode(Sha256::digest(form["code_verifier"].as_bytes())), query["code_challenge"]);
            let header = json!({"kid":"offline","alg":"RS256"});
            let claims = json!({"iss":ISSUER,"aud":"issued","sub":"test-user","nonce":query["nonce"],"exp":jsonwebtoken::get_current_timestamp()+600});
            let input = format!("{}.{}",URL_SAFE_NO_PAD.encode(header.to_string()),URL_SAFE_NO_PAD.encode(claims.to_string()));
            let data = key.with_extension("data");
            std::fs::write(&data,&input).unwrap();
            let sig = Command::new("openssl").args(["dgst","-sha256","-sign"]).arg(key).arg(data).output().unwrap();
            assert!(sig.status.success());
            let jwt = format!("{input}.{}",URL_SAFE_NO_PAD.encode(sig.stdout));
            Json(json!({"id_token":jwt,"access_token":"offline-grant","scope":SCOPE,"expires_in":600}))
        }))
        .route("/models",get(move |headers:http::HeaderMap| async move {
            check(&headers);
            Json(json!({"models":[{"slug":"fixture","visibility":"list"}]}))
        }))
        .route("/responses",post(move |headers:http::HeaderMap, Json(body):Json<Value>| async move {
            check(&headers);
            assert_eq!(body["model"],"fixture");
            assert_eq!(body["store"],false);
            assert_eq!(body["stream"],true);
            let delta=json!({"type":"response.output_text.delta","item_id":"i","output_index":0,"content_index":0,"delta":"OK"});
            let done=json!({"type":"response.completed","response":{"status":"completed","model":"fixture","output":[],"usage":{"input_tokens":3,"output_tokens":2}}});
            format!("data: {delta}\n\ndata: {done}\n\n")
        }));
    let socket = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", socket.local_addr().unwrap());
    let server = tokio::spawn(async move { axum::serve(socket, app).await.unwrap() });
    let http = reqwest::Client::builder().no_proxy().build().unwrap();
    let browser = http.clone();
    let mut session = Session {
        host: "host".into(),
        client: NEW.into(),
        subject: String::new(),
        access: String::new(),
        email: None,
        expires: 0,
        refresh: None,
    };
    login(
        &http,
        &mut session,
        move |url| {
            let query: HashMap<_, _> = url.query_pairs().into_owned().collect();
            assert_eq!(query["client_id"], NEW);
            let mut redirect = Url::parse(&query["redirect_uri"]).unwrap();
            assert_eq!(redirect.host_str(), Some("127.0.0.1"));
            redirect
                .query_pairs_mut()
                .append_pair("state", &query["state"])
                .append_pair("code", "test-code")
                .append_pair("client_id", "issued");
            *challenge.lock().unwrap() = query;
            tokio::spawn(async move { browser.get(redirect).send().await.unwrap() });
            Ok(())
        },
        &format!("{base}/token"),
        &format!("{base}/keys"),
    )
    .await
    .unwrap();
    assert!(session.valid());
    assert_eq!(session.subject, "test-user");
    let report = catalog(&http, &session, &base).await.unwrap();
    assert!(!report.to_string().contains("offline-grant"));
    let model = report["models"][0]["name"].as_str().unwrap().to_owned();
    let provider = ChatGpt {
        configured: session.valid(),
        access: Arc::new(move || Ok(session.access.clone())),
        test_endpoint: Some(format!("{base}/responses")),
        model: model.clone(),
        transport: HttpTransport::new().unwrap(),
        timeout: Duration::from_secs(5),
    };
    let response = provider
        .chat(llm::ChatRequest {
            model,
            system: None,
            messages: vec![llm::Message::user_text("Hello")],
            tools: vec![],
            tool_choice: llm::ToolChoice::Auto,
            max_tokens: None,
            temperature: None,
            top_p: None,
            stop_sequences: vec![],
            extra: json!({}),
        })
        .await
        .unwrap();
    assert_eq!(response.usage.output_tokens, 2);
    assert!(matches!(&response.content[0],llm::ContentBlock::Text{text} if text=="OK"));
    server.abort();
}
