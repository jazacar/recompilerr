//! Sends the requests of the build agent to the AI models and adds the OpenCode token, so that the
//! token never enters the worker. It only accepts the models of the job and always calls the same
//! host.

use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use axum::body::Body;
use axum::extract::{Request, State};
use axum::http::{header, HeaderName, Method, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::{Json, Router};
use serde::Deserialize;
use tokio::net::UnixListener;
use tokio::sync::Semaphore;
use tokio::task::JoinHandle;

use crate::util::app_logger;

pub const OPENCODE_MODELS_URL: &str = "https://opencode.ai/inference";
/// Path of each provider in the gateway, by its name in OpenCode
pub const PROVIDER_PATHS: [(&str, &str); 2] = [("opencode", "zen"), ("opencode-go", "go")];
const MAX_BODY_BYTES: usize = 32 * 1024 * 1024;
const MAX_PARALLEL_REQUESTS: usize = 8;
/// To receive a request, which comes from this same machine
const BODY_TIMEOUT: Duration = Duration::from_secs(60);
/// Between two parts of an answer. Models can think for minutes.
const READ_TIMEOUT: Duration = Duration::from_secs(10 * 60);

/// Stops listening when it is dropped.
pub struct ModelGateway {
    task: JoinHandle<()>,
}

struct GatewayState {
    client: reqwest::Client,
    upstream: String,
    token: String,
    /// With their provider, as in `opencode/big-pickle`
    models: Vec<String>,
    slots: Arc<Semaphore>,
}

#[derive(Debug, PartialEq, Eq)]
struct Endpoint {
    /// After the URL of the provider
    path: String,
    auth_header: HeaderName,
    /// In the other formats the model is in the body
    model: Option<String>,
}

#[derive(Deserialize)]
struct ModelField {
    model: String,
}

impl ModelGateway {
    /// `group` can connect to the socket.
    pub fn start(
        socket: &Path,
        group: u32,
        upstream: &str,
        token: &str,
        models: Vec<String>,
    ) -> Result<Self, String> {
        let error = |e: std::io::Error| format!("cannot start the model gateway: {}", e);
        let client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(20))
            .read_timeout(READ_TIMEOUT)
            .build()
            .map_err(|e| format!("cannot start the model gateway: {}", e))?;
        let state = Arc::new(GatewayState {
            client,
            upstream: upstream.trim_end_matches('/').to_string(),
            token: token.trim().to_string(),
            models,
            slots: Arc::new(Semaphore::new(MAX_PARALLEL_REQUESTS)),
        });
        let listener = UnixListener::bind(socket).map_err(error)?;
        std::os::unix::fs::chown(socket, None, Some(group)).map_err(error)?;
        std::fs::set_permissions(socket, std::fs::Permissions::from_mode(0o660)).map_err(error)?;
        let app = Router::new().fallback(forward).with_state(state);
        let task = tokio::spawn(async move {
            if let Err(err) = axum::serve(listener, app).await {
                app_logger::warn("ModelGateway::start", &err.to_string());
            }
        });
        Ok(Self { task })
    }
}

impl Drop for ModelGateway {
    fn drop(&mut self) {
        self.task.abort();
    }
}

fn endpoint(path: &str) -> Option<Endpoint> {
    let with = |api: &str, auth_header| {
        Some(Endpoint { path: format!("{}/{}", api, path), auth_header, model: None })
    };
    match path {
        "chat/completions" | "responses" => with("openai/v1", header::AUTHORIZATION),
        "messages" => with("anthropic/v1", HeaderName::from_static("x-api-key")),
        _ => {
            let (model, action) = path.strip_prefix("models/")?.split_once(':')?;
            let valid_model = !model.is_empty()
                && !model.contains("..")
                && model.chars().all(|c| c.is_ascii_alphanumeric() || "-._".contains(c));
            let valid_action = matches!(action, "generateContent" | "streamGenerateContent");
            (valid_model && valid_action).then(|| Endpoint {
                path: format!("google/v1beta/{}", path),
                auth_header: HeaderName::from_static("x-goog-api-key"),
                model: Some(model.to_string()),
            })
        }
    }
}

/// Never says more than this: an error of the client could contain the address or the token.
fn refuse(status: StatusCode, message: &str) -> Response {
    let body = serde_json::json!({ "error": { "message": message } });
    (status, Json(body)).into_response()
}

async fn forward(State(state): State<Arc<GatewayState>>, request: Request) -> Response {
    let (parts, body) = request.into_parts();
    let path = parts.uri.path().trim_start_matches('/');
    let target = path.split_once('/').and_then(|(prefix, rest)| {
        let (provider, _) = PROVIDER_PATHS.iter().find(|(_, path)| *path == prefix)?;
        Some((*provider, endpoint(rest)?))
    });
    let (Some((provider, endpoint)), Method::POST) = (target, parts.method) else {
        return refuse(StatusCode::NOT_FOUND, "This address is not available in a build.");
    };
    let Ok(slot) = Arc::clone(&state.slots).try_acquire_owned() else {
        return refuse(StatusCode::TOO_MANY_REQUESTS, "Too many requests at the same time.");
    };
    let length = parts.headers.get(header::CONTENT_LENGTH);
    let length = length.and_then(|value| value.to_str().ok()?.parse::<usize>().ok());
    let body = tokio::time::timeout(BODY_TIMEOUT, axum::body::to_bytes(body, MAX_BODY_BYTES));
    let body = match length {
        Some(length) if length > MAX_BODY_BYTES => None,
        _ => body.await.ok().and_then(Result::ok),
    };
    let Some(body) = body else {
        return refuse(StatusCode::PAYLOAD_TOO_LARGE, "The request is too long or incomplete.");
    };
    let model = match endpoint.model {
        Some(model) => model,
        None => match serde_json::from_slice::<ModelField>(&body) {
            Ok(field) => field.model,
            Err(_) => return refuse(StatusCode::BAD_REQUEST, "The request is not valid."),
        },
    };
    if !state.models.contains(&format!("{}/{}", provider, model)) {
        return refuse(StatusCode::FORBIDDEN, "This model is not the one of the build.");
    }

    let plan = if provider == "opencode-go" { "/go" } else { "" };
    // The only parameter in use, for the answers in parts of the Google format
    let query = if parts.uri.query().is_some_and(|q| q.split('&').any(|p| p == "alt=sse")) {
        "?alt=sse"
    } else {
        ""
    };
    let url = format!("{}{}/{}{}", state.upstream, plan, endpoint.path, query);
    let secret = if endpoint.auth_header == header::AUTHORIZATION {
        format!("Bearer {}", state.token)
    } else {
        state.token.clone()
    };
    let mut upstream = state.client.post(url).header(endpoint.auth_header, secret).body(body);
    for name in ["content-type", "accept", "user-agent", "anthropic-version", "anthropic-beta"] {
        if let Some(value) = parts.headers.get(name) {
            upstream = upstream.header(name, value.clone());
        }
    }
    let answer = match upstream.send().await {
        Ok(answer) if !answer.status().is_redirection() => answer,
        _ => return refuse(StatusCode::BAD_GATEWAY, "The model service did not answer."),
    };
    let mut response = Response::builder().status(answer.status());
    for name in ["content-type", "retry-after"] {
        if let Some(value) = answer.headers().get(name) {
            response = response.header(name, value.clone());
        }
    }
    // The slot is free again when the answer ends
    let stream = futures::StreamExt::map(answer.bytes_stream(), move |part| {
        let _slot = &slot;
        part.map_err(|_| std::io::Error::other("the answer of the model was cut"))
    });
    response
        .body(Body::from_stream(stream))
        .unwrap_or_else(|_| refuse(StatusCode::BAD_GATEWAY, "The answer is not valid."))
}
