use axum::extract::FromRequestParts;
use axum::http::request::Parts;

use crate::api::auth_middleware::AuthUser;
use crate::api::downloads::download_target::DownloadTarget;
use crate::api::error::ApiError;
use crate::data::model::error_code::ErrorCode;
use crate::data::model::user::User;
use crate::di::app_state::AppState;

/// Who downloads: the user of the session, or the one of the link in `ticket`. The user is read again
/// for each request, and the handler checks the role and that the link is for the requested file.
pub struct DownloadAccess {
    pub user: User,
    /// None without a link: the user can ask for any file.
    pub link_target: Option<DownloadTarget>,
    /// Of the link. Never write it to a log.
    pub ticket: Option<String>,
}

impl FromRequestParts<AppState> for DownloadAccess {
    type Rejection = ApiError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        let ticket = parts
            .uri
            .query()
            .and_then(|query| query.split('&').find_map(|pair| pair.strip_prefix("ticket=")));
        let Some(ticket) = ticket else {
            let AuthUser(user) = AuthUser::from_request_parts(parts, state).await?;
            return Ok(Self { user, link_target: None, ticket: None });
        };

        let ticket = ticket.to_string();
        let (user_id, target) = state.download_links.find(&ticket).ok_or_else(invalid_link)?;
        let user = state.user_repo.find_by_id(&user_id).await?;
        let user = user.filter(|user| user.active).ok_or_else(invalid_link)?;
        Ok(Self { user, link_target: Some(target), ticket: Some(ticket) })
    }
}

pub fn invalid_link() -> ApiError {
    ApiError::new(
        ErrorCode::DownloadLinkInvalid,
        "this download link has expired, start the download again from the web",
    )
}
