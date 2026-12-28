use std::convert::Infallible;
use std::sync::Arc;
use std::time::Duration;

use axum::extract::State;
use axum::response::sse::{Event, KeepAlive, Sse};
use futures::stream::{self, Stream};
use serde::Serialize;
use tokio_stream::wrappers::BroadcastStream;
use tokio_stream::StreamExt;

use crate::api::auth_middleware::AuthUser;
use crate::api::error::ApiError;
use crate::data::model::server_status::ServerStatus;
use crate::data::model::sse_event::SseEvent;
use crate::data::model::user_role::UserRole;
use crate::di::app_state::AppState;
use crate::engine::storage::storage_scope::StorageScope;

#[utoipa::path(
    get,
    path = "/api/v1/events",
    tag = "Events",
    responses((status = 200, description = "Server-Sent Events live stream"))
)]
pub async fn sse_events(
    State(state): State<AppState>,
    AuthUser(user): AuthUser,
) -> Result<Sse<impl Stream<Item = Result<Event, Infallible>>>, ApiError> {
    let rx = state.sse_tx.subscribe();
    let is_admin = user.role == UserRole::Admin;

    let initial_status = state.scheduler.server_status().await?;
    // Changes with the status events, which come in order with those of the games
    let mut scope = status_scope(&initial_status);
    let initial_stream = stream::iter(status_event(initial_status, is_admin).map(Ok));

    let scheduler = Arc::clone(&state.scheduler);
    let live_stream = BroadcastStream::new(rx)
        .then(move |msg| {
            let scheduler = Arc::clone(&scheduler);
            async move {
                match msg {
                    Ok(ev) => Some(ev),
                    // The lost events may include a change of storage mode
                    Err(_) => {
                        let status = scheduler.server_status().await.ok()?;
                        Some(SseEvent::ServerStatus(Box::new(status)))
                    }
                }
            }
        })
        .filter_map(move |ev| match ev? {
            SseEvent::GameUpdated(game) => {
                if !scope.contains(&game) {
                    return None;
                }
                let safe_game = if is_admin {
                    *game
                } else {
                    (*game).redact_for_user()
                };
                json_event("game_updated", &safe_game)
            }
            SseEvent::GameDeleted(game) => scope
                .contains(&game)
                .then(|| json_event("game_deleted", &serde_json::json!({ "id": game.id })))?,
            SseEvent::ServerStatus(status) => {
                scope = status_scope(&status);
                status_event(*status, is_admin)
            }
            SseEvent::BuildMetrics(metrics) => {
                if !is_admin {
                    return None;
                }
                json_event("build_metrics", &metrics)
            }
        })
        .map(Ok);

    let combined = initial_stream.chain(live_stream);

    Ok(Sse::new(combined).keep_alive(
        KeepAlive::new()
            .interval(Duration::from_secs(15))
            .text("ping"),
    ))
}

fn status_scope(status: &ServerStatus) -> StorageScope {
    status
        .active_cloud_provider
        .map_or(StorageScope::Local, |id| StorageScope::of_provider(id, status.storage_id))
}

fn status_event(status: ServerStatus, is_admin: bool) -> Option<Event> {
    let safe_status = if is_admin {
        status
    } else {
        status.redact_for_user()
    };
    json_event("server_status", &safe_status)
}

fn json_event(name: &str, data: &impl Serialize) -> Option<Event> {
    let json = serde_json::to_string(data).ok()?;
    Some(Event::default().event(name).data(json))
}
