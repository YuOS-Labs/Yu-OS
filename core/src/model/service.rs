//! Foreground entry point for `yuos-model.service` (`yu model serve`).
//!
//! Runs the per-user unified local Model Broker over
//! `$XDG_RUNTIME_DIR/yuos-model/broker.sock`. The embedding model loads at start
//! and stays loaded; every other model loads on demand.

use std::sync::Arc;

use serde_json::{json, Value};

#[cfg(unix)]
pub fn serve() -> Result<Value, String> {
    if unsafe { libc::geteuid() } == 0 {
        return Err("local model broker must run as a non-root user".into());
    }

    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .map_err(|e| format!("start broker tokio runtime: {e}"))?;

    rt.block_on(serve_async())
}

#[cfg(not(unix))]
pub fn serve() -> Result<Value, String> {
    Err("local model broker daemon is only supported on Unix".into())
}

#[cfg(unix)]
async fn serve_async() -> Result<Value, String> {
    use std::os::unix::fs::PermissionsExt;

    use axum::body::Body;
    use axum::extract::State;
    use axum::http::{header, StatusCode};
    use axum::response::Response;
    use axum::routing::{get, post};
    use axum::{Json, Router};
    use futures_util::stream;
    use tokio::net::UnixListener;

    use super::broker::adapter::ModelSpec;
    use super::broker::pressure::PressureWatcher;
    use super::broker::ModelBroker;
    use super::ipc::{
        broker_socket_path, slots_dir, InferEnvelope, UnloadEnvelope, UnloadReply,
    };

    let sock = broker_socket_path()?;
    let slots = slots_dir()?;
    std::fs::create_dir_all(&slots).map_err(|e| format!("create broker slots dir: {e}"))?;
    let _ = std::fs::remove_file(&sock);

    let listener = UnixListener::bind(&sock)
        .map_err(|e| format!("bind broker socket {}: {e}", sock.display()))?;
    let _ = std::fs::set_permissions(&sock, std::fs::Permissions::from_mode(0o600));

    let broker = Arc::new(ModelBroker::with_default_adapters(slots));

    let embed_broker = broker.clone();
    tokio::spawn(async move {
        super::tasks::llama_embed::replace_previous_model().await;
        if let Some(spec) = super::tasks::llama_embed::installed_spec() {
            if let Err(error) = embed_broker.load(spec).await {
                eprintln!("yuos-model: cannot load the embedding model: {error}");
            }
        }
    });

    // Event-driven eviction: kernel PSI (`poll(POLLPRI)`) for memory pressure
    // and exact idle deadlines with zero periodic polling when idle.
    let pressure_notify = Arc::new(tokio::sync::Notify::new());
    let _pressure_watcher = PressureWatcher::start(pressure_notify.clone());
    let maint_broker = broker.clone();
    let maint_task = tokio::spawn(async move {
        loop {
            let next_idle = maint_broker.evict_idle().await;
            tokio::select! {
                _ = pressure_notify.notified() => {
                    maint_broker.evict_under_pressure().await;
                }
                _ = maint_broker.wait_activity() => {}
                _ = async {
                    match next_idle {
                        Some(deadline) => {
                            tokio::time::sleep_until(tokio::time::Instant::from_std(deadline)).await
                        }
                        None => std::future::pending::<()>().await,
                    }
                } => {}
            }
        }
    });

    async fn health() -> &'static str {
        "ok"
    }

    async fn status(State(broker): State<Arc<ModelBroker>>) -> Json<Value> {
        Json(serde_json::to_value(broker.status().await).unwrap_or_else(|_| json!({})))
    }

    async fn load_model(
        State(broker): State<Arc<ModelBroker>>,
        Json(spec): Json<ModelSpec>,
    ) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
        broker
            .load(spec)
            .await
            .map(|st| Json(serde_json::to_value(st).unwrap_or_else(|_| json!({}))))
            .map_err(|err| (StatusCode::BAD_REQUEST, Json(json!({ "error": err }))))
    }

    async fn unload_model(
        State(broker): State<Arc<ModelBroker>>,
        Json(req): Json<UnloadEnvelope>,
    ) -> Result<Json<UnloadReply>, (StatusCode, Json<Value>)> {
        broker
            .unload(&req.id)
            .await
            .map(|unloaded| Json(UnloadReply { unloaded }))
            .map_err(|err| (StatusCode::CONFLICT, Json(json!({ "error": err }))))
    }

    async fn infer(
        State(broker): State<Arc<ModelBroker>>,
        Json(env): Json<InferEnvelope>,
    ) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
        // Runs to its end when the caller gives up; stopping halfway would leave
        // the model marked busy forever.
        tokio::spawn(async move { broker.infer(env.spec, env.priority, env.request).await })
            .await
            .unwrap_or_else(|error| Err(error.to_string()))
            .map(|resp| Json(serde_json::to_value(resp).unwrap_or_else(|_| json!({}))))
            .map_err(|err| (StatusCode::BAD_REQUEST, Json(json!({ "error": err }))))
    }

    async fn infer_stream(
        State(broker): State<Arc<ModelBroker>>,
        Json(env): Json<InferEnvelope>,
    ) -> Result<Response, (StatusCode, Json<Value>)> {
        let rx = broker
            .infer_stream(env.spec, env.priority, env.request)
            .await
            .map_err(|err| (StatusCode::BAD_REQUEST, Json(json!({ "error": err }))))?;

        let sse_stream = stream::unfold(rx, |mut rx| async move {
            let chunk = rx.recv().await?;
            let line = match serde_json::to_string(&chunk) {
                Ok(json) => format!("data: {json}\n\n"),
                Err(_) => return None,
            };
            Some((Ok::<_, std::io::Error>(bytes::Bytes::from(line)), rx))
        });

        Response::builder()
            .status(StatusCode::OK)
            .header(header::CONTENT_TYPE, "text/event-stream")
            .header(header::CACHE_CONTROL, "no-cache")
            .body(Body::from_stream(sse_stream))
            .map_err(|e| {
                (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    Json(json!({ "error": e.to_string() })),
                )
            })
    }

    let app = Router::new()
        .route("/health", get(health))
        .route("/v1/status", get(status))
        .route("/v1/load", post(load_model))
        .route("/v1/unload", post(unload_model))
        .route("/v1/infer", post(infer))
        .route("/v1/infer/stream", post(infer_stream))
        .with_state(broker.clone());

    let shutdown = async {
        let mut sigterm =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()).ok();
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {}
            _ = async {
                if let Some(ref mut s) = sigterm {
                    s.recv().await;
                } else {
                    std::future::pending::<()>().await;
                }
            } => {}
        }
    };

    let serve_result = axum::serve(listener, app)
        .with_graceful_shutdown(shutdown)
        .await
        .map_err(|e| format!("broker server error: {e}"));

    maint_task.abort();
    broker.unload_all().await;
    let _ = std::fs::remove_file(&sock);

    serve_result?;
    Ok(json!({ "status": "stopped" }))
}

