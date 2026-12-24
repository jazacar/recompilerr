use std::convert::Infallible;
use std::time::Duration;

use axum::extract::State;
use axum::response::sse::{Event, KeepAlive, Sse};
use futures::stream::{self, Stream};
use tokio_stream::wrappers::BroadcastStream;
use tokio_stream::StreamExt;

use crate::api::auth_middleware::AuthUser;
use crate::data::model::server_status::ServerStatus;
use crate::data::model::sse_event::SseEvent;
use crate::data::model::user_role::UserRole;
use crate::di::app_state::AppState;

#[utoipa::path(
    get,
    path = "/api/v1/events",
    tag = "Events",
    responses((status = 200, description = "Server-Sent Events live stream"))
)]
pub async fn sse_events(
    State(state): State<AppState>,
    AuthUser(user): AuthUser,
) -> Sse<impl Stream<Item = Result<Event, Infallible>>> {
    let rx = state.sse_tx.subscribe();
    let is_admin = user.role == UserRole::Admin;

    let visible = move |status: ServerStatus| {
        if is_admin { status } else { status.redact_for_user() }
    };
    let initial_status = visible(state.scheduler.server_status().await);
    let initial_event = serde_json::to_string(&initial_status)
        .ok()
        .map(|data| Ok(Event::default().event("server_status").data(data)));

    let initial_stream = stream::iter(initial_event);

    let live_stream = BroadcastStream::new(rx).filter_map(move |msg| {
        let ev = match msg {
            Ok(ev) => ev,
            Err(_) => return None,
        };

        let event_name = ev.event_name();
        let json_payload = match ev {
            SseEvent::GameUpdated(game) => {
                let safe_game = if is_admin {
                    *game
                } else {
                    (*game).redact_for_user()
                };
                serde_json::to_string(&safe_game).ok()
            }
            SseEvent::GameDeleted { id } => {
                serde_json::to_string(&serde_json::json!({ "id": id })).ok()
            }
            SseEvent::ServerStatus(status) => serde_json::to_string(&visible(*status)).ok(),
        };

        json_payload.map(|data| Ok(Event::default().event(event_name).data(data)))
    });

    let combined = initial_stream.chain(live_stream);

    Sse::new(combined).keep_alive(
        KeepAlive::new()
            .interval(Duration::from_secs(15))
            .text("ping"),
    )
}
