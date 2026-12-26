use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::Json;
use chrono::Utc;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::api::auth_middleware::AdminUser;
use crate::api::error::ApiError;
use crate::api::handlers::auth_handler::MIN_USERNAME_LEN;
use crate::data::model::error_code::ErrorCode;
use crate::data::model::user::User;
use crate::data::model::user_role::UserRole;
use crate::di::app_state::AppState;
use crate::engine::ai::ai_runtime_config::user_agent_home_root;
use crate::util::app_logger;
use crate::util::crypto::validate_new_password;

#[derive(Debug, Deserialize, ToSchema)]
pub struct CreateUserRequest {
    pub username: String,
    pub display_name: String,
    pub password: String,
    pub role: UserRole,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct UpdateUserRequest {
    pub display_name: Option<String>,
    pub role: Option<UserRole>,
    pub active: Option<bool>,
    pub password: Option<String>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct DeletedResponse {
    pub deleted: bool,
}

#[utoipa::path(
    get,
    path = "/api/v1/users",
    tag = "Users",
    responses((status = 200, description = "List all users", body = [User]))
)]
pub async fn list_users(
    State(state): State<AppState>,
    AdminUser(_admin): AdminUser,
) -> Result<Json<Vec<User>>, ApiError> {
    let mut users = state.user_repo.list().await?;
    let configured_ids = state
        .user_ai_repo
        .list_configured_user_ids()
        .await
        .unwrap_or_default();
    for u in &mut users {
        u.ai_configured = configured_ids.contains(&u.id);
    }
    Ok(Json(users))
}

#[utoipa::path(
    post,
    path = "/api/v1/users",
    tag = "Users",
    request_body = CreateUserRequest,
    responses(
        (status = 201, description = "Created user", body = User),
        (status = 409, description = "Username already exists")
    )
)]
pub async fn create_user(
    State(state): State<AppState>,
    AdminUser(_admin): AdminUser,
    Json(req): Json<CreateUserRequest>,
) -> Result<(StatusCode, Json<User>), ApiError> {
    let username = req.username.trim().to_string();
    if username.len() < MIN_USERNAME_LEN {
        return Err(ApiError::new(
            ErrorCode::UsernameTooShort,
            format!("username must be at least {} characters", MIN_USERNAME_LEN),
        )
        .with("min", MIN_USERNAME_LEN));
    }
    validate_new_password(&req.password)?;
    if state.user_repo.find_by_username(&username).await?.is_some() {
        return Err(ApiError::new(
            ErrorCode::UsernameTaken,
            format!("username '{}' already exists", username),
        )
        .with("username", username.as_str()));
    }

    let display_name = if req.display_name.trim().is_empty() {
        username.clone()
    } else {
        req.display_name.trim().to_string()
    };

    let user = User {
        id: format!("u-{}", Uuid::new_v4().simple()),
        username: username.clone(),
        display_name: display_name.clone(),
        initials: User::compute_initials(&display_name, &username),
        role: req.role,
        active: true,
        password_hash: state.password_worker.hash(req.password).await.map_err(ApiError::internal)?,
        last_login_at: None,
        created_at: Utc::now().to_rfc3339(),
        ai_configured: false,
    };

    let created = state.user_repo.create(&user).await?;
    app_logger::info(
        "users_handler::create_user",
        &format!("created user={} role={}", created.username, created.role.as_str()),
    );
    Ok((StatusCode::CREATED, Json(created)))
}

#[utoipa::path(
    patch,
    path = "/api/v1/users/{id}",
    tag = "Users",
    params(("id" = String, Path, description = "User ID")),
    request_body = UpdateUserRequest,
    responses((status = 200, description = "Updated user", body = User))
)]
pub async fn update_user(
    State(state): State<AppState>,
    AdminUser(admin): AdminUser,
    Path(id): Path<String>,
    Json(req): Json<UpdateUserRequest>,
) -> Result<Json<User>, ApiError> {
    let mut target = state
        .user_repo
        .find_by_id(&id)
        .await?
        .ok_or_else(|| ApiError::new(ErrorCode::UserNotFound, format!("user {} not found", id)))?;

    if target.id == admin.id {
        if let Some(role) = req.role {
            if role != UserRole::Admin {
                return Err(ApiError::new(
                    ErrorCode::CannotDemoteSelf,
                    "cannot demote your own administrator account",
                ));
            }
        }
        if req.active == Some(false) {
            return Err(ApiError::new(
                ErrorCode::CannotDisableSelf,
                "cannot disable your own account",
            ));
        }
    }

    if let Some(display_name) = req.display_name {
        let trimmed = display_name.trim();
        if !trimmed.is_empty() {
            target.display_name = trimmed.to_string();
            target.initials = User::compute_initials(&target.display_name, &target.username);
        }
    }
    if let Some(role) = req.role {
        target.role = role;
    }
    if let Some(active) = req.active {
        target.active = active;
    }
    if let Some(password) = req.password {
        validate_new_password(&password)?;
        target.password_hash = state
            .password_worker
            .hash(password)
            .await
            .map_err(ApiError::internal)?;
    }

    let updated = state.user_repo.update(&target).await?;
    if !updated.active || updated.role != UserRole::Admin {
        let now = Utc::now().to_rfc3339();
        let _ = state.api_token_repo.revoke_by_user(&updated.id, &now).await;
        let target_id = updated.id.clone();
        let _ = state
            .settings_repo
            .update_settings(&mut |settings| {
                if settings.api_unauthenticated_admin_user_id.as_deref() == Some(target_id.as_str())
                {
                    settings.api_auth_required = true;
                    settings.api_unauthenticated_admin_user_id = None;
                    return true;
                }
                false
            })
            .await;
    }
    Ok(Json(updated))
}

#[utoipa::path(
    delete,
    path = "/api/v1/users/{id}",
    tag = "Users",
    params(("id" = String, Path, description = "User ID")),
    responses((status = 200, description = "Deleted user", body = DeletedResponse))
)]
pub async fn delete_user(
    State(state): State<AppState>,
    AdminUser(admin): AdminUser,
    Path(id): Path<String>,
) -> Result<Json<DeletedResponse>, ApiError> {
    if id == admin.id {
        return Err(ApiError::new(
            ErrorCode::CannotDeleteSelf,
            "cannot delete your own administrator account",
        ));
    }
    let deleted = state.user_repo.delete(&id).await?;
    if !deleted {
        return Err(ApiError::new(ErrorCode::UserNotFound, format!("user {} not found", id)));
    }
    let now = Utc::now().to_rfc3339();
    let _ = state.api_token_repo.revoke_by_user(&id, &now).await;
    let _ = state.user_ai_repo.delete(&id).await;
    let user_home = user_agent_home_root(&state.config, &id);
    if user_home.exists() {
        let _ = std::fs::remove_dir_all(&user_home);
    }
    let target_id = id.clone();
    let _ = state
        .settings_repo
        .update_settings(&mut |settings| {
            if settings.api_unauthenticated_admin_user_id.as_deref() == Some(target_id.as_str()) {
                settings.api_auth_required = true;
                settings.api_unauthenticated_admin_user_id = None;
                return true;
            }
            false
        })
        .await;
    Ok(Json(DeletedResponse { deleted: true }))
}
