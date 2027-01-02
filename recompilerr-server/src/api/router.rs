use axum::extract::DefaultBodyLimit;
use axum::http::header::RETRY_AFTER;
use axum::http::Request;
use axum::routing::{delete, get, patch, post};
use axum::{Json, Router};
use tower_http::cors::{Any, CorsLayer};
use tower_http::trace::TraceLayer;
use tracing::Span;
use utoipa::OpenApi;

use crate::api::error::ErrorBody;
use crate::api::error_responses::ErrorResponses;
use crate::api::handlers::{
    api_tokens_handler, auth_handler, build_logs_handler, cloud_handler, consoles_handler,
    downloads_handler, events_handler, games_handler, i18n_handler, settings_handler,
    upload_handler, user_ai_handler, users_handler, webdav_export, webdav_handler, webdav_import,
};
use crate::api::handlers::new_game::NewGameResponse;
use crate::api::mcp::mcp_handler;
use crate::config::APP_VERSION;
use crate::data::model::ai_config::AiConfig;
use crate::data::model::ai_config_mode::AiConfigMode;
use crate::data::model::ai_models_response::AiModelsResponse;
use crate::data::model::ai_provider_id::AiProviderId;
use crate::data::model::ai_provider_info::AiProviderInfo;
use crate::data::model::ai_transport_mode::AiTransportMode;
use crate::data::model::ai_usage_response::AiUsageResponse;
use crate::data::model::api_token::ApiToken;
use crate::data::model::app_settings::AppSettings;
use crate::data::model::blackout_window::BlackoutWindow;
use crate::data::model::build_artifact::BuildArtifact;
use crate::data::model::build_cache_mode::BuildCacheMode;
use crate::data::model::build_log_info::BuildLogInfo;
use crate::data::model::build_metrics::BuildMetrics;
use crate::data::model::build_strategy::BuildStrategy;
use crate::data::model::cloud_config::CloudConfig;
use crate::data::model::cloud_export::CloudExport;
use crate::data::model::cloud_export_result::CloudExportResult;
use crate::data::model::cloud_file_entry::CloudFileEntry;
use crate::data::model::cloud_import::CloudImport;
use crate::data::model::cloud_import_status::CloudImportStatus;
use crate::data::model::cloud_import_step::CloudImportStep;
use crate::data::model::cloud_oauth_mode::CloudOAuthMode;
use crate::data::model::cloud_picker_session::CloudPickerSession;
use crate::data::model::cloud_provider_id::CloudProviderId;
use crate::data::model::cloud_provider_info::CloudProviderInfo;
use crate::data::model::coded_error::CodedError;
use crate::data::model::console_detection::ConsoleDetection;
use crate::data::model::console_id::ConsoleId;
use crate::data::model::console_info::ConsoleInfo;
use crate::data::model::create_api_token_request::CreateApiTokenRequest;
use crate::data::model::create_api_token_response::CreateApiTokenResponse;
use crate::data::model::detection_confidence::DetectionConfidence;
use crate::data::model::firmware_keys_check::FirmwareKeysCheck;
use crate::data::model::firmware_keys_status::FirmwareKeysStatus;
use crate::data::model::detection_signal::DetectionSignal;
use crate::data::model::detection_signal_kind::DetectionSignalKind;
use crate::data::model::download_link::DownloadLink;
use crate::data::model::error_code::ErrorCode;
use crate::data::model::error_param::ErrorParam;
use crate::data::model::game::Game;
use crate::data::model::game_repo_info::GameRepoInfo;
use crate::data::model::game_status::GameStatus;
use crate::data::model::gpu_vendor::GpuVendor;
use crate::data::model::job_log::JobLog;
use crate::data::model::language_bundle::LanguageBundle;
use crate::data::model::language_info::LanguageInfo;
use crate::data::model::opencode_local_stats::OpenCodeLocalStats;
use crate::data::model::opencode_models_response::OpenCodeModelsResponse;
use crate::data::model::opencode_quota_window::OpenCodeQuotaWindow;
use crate::data::model::opencode_usage_response::OpenCodeUsageResponse;
use crate::data::model::platform_repo_assignment::PlatformRepoAssignment;
use crate::data::model::platform_repo_status::PlatformRepoStatus;
use crate::data::model::platform_verdict::PlatformVerdict;
use crate::data::model::project_candidate::ProjectCandidate;
use crate::data::model::server_status::ServerStatus;
use crate::data::model::storage_backend_mode::StorageBackendMode;
use crate::data::model::storage_stats::StorageStats;
use crate::data::model::target_os::TargetOs;
use crate::data::model::target_os_flags::TargetOsFlags;
use crate::data::model::upload_session::UploadSession;
use crate::data::model::upstream_author::UpstreamAuthor;
use crate::data::model::upstream_contributor::UpstreamContributor;
use crate::data::model::upstream_funding_link::UpstreamFundingLink;
use crate::data::model::upstream_project_metadata::UpstreamProjectMetadata;
use crate::data::model::upstream_social_link::UpstreamSocialLink;
use crate::data::model::user::User;
use crate::data::model::user_ai_settings_response::UserAiSettingsResponse;
use crate::data::model::user_role::UserRole;
use crate::data::model::webdav_config::WebdavConfig;
use crate::data::model::webdav_info::WebdavInfo;
use crate::data::model::webdav_test_step::WebdavTestStep;
use crate::di::app_state::AppState;
use crate::engine::ai::ai_provider::AiConnectionTest;

#[derive(OpenApi)]
#[openapi(
    info(
        title = "Recompilerr API",
        description = "Self-hosted static recompilation server REST & SSE API"
    ),
    paths(
        auth_handler::health,
        i18n_handler::list_languages,
        i18n_handler::get_language_bundle,
        auth_handler::auth_status,
        auth_handler::setup,
        auth_handler::login,
        auth_handler::me,
        auth_handler::change_password,
        users_handler::list_users,
        users_handler::create_user,
        users_handler::update_user,
        users_handler::delete_user,
        api_tokens_handler::list_api_tokens,
        api_tokens_handler::create_api_token,
        api_tokens_handler::revoke_api_token,
        mcp_handler::mcp_post,
        mcp_handler::mcp_get,
        mcp_handler::mcp_delete,
        consoles_handler::list_consoles,
        consoles_handler::detect_archive_console,
        consoles_handler::upload_console_keys,
        consoles_handler::upload_console_firmware,
        consoles_handler::delete_console_firmware,
        games_handler::list_games,
        games_handler::get_game,
        games_handler::update_game,
        games_handler::upload_cover,
        games_handler::fetch_online_cover,
        games_handler::get_cover,
        games_handler::delete_game,
        games_handler::search_game_projects,
        games_handler::refresh_game_projects,
        games_handler::recompile_game,
        games_handler::cancel_game_build,
        games_handler::retry_pending_uploads,
        games_handler::discard_pending_upload,
        games_handler::delete_build,
        build_logs_handler::list_build_logs,
        build_logs_handler::download_build_log,
        build_logs_handler::create_build_log_link,
        downloads_handler::download_build,
        downloads_handler::create_download_link,
        upload_handler::create_upload,
        upload_handler::list_uploads,
        upload_handler::upload_chunk,
        upload_handler::complete_upload,
        upload_handler::cancel_upload,
        settings_handler::get_server_status,
        settings_handler::get_settings,
        settings_handler::update_settings,
        settings_handler::list_opencode_models,
        settings_handler::get_opencode_usage,
        settings_handler::test_opencode,
        settings_handler::list_ai_providers,
        settings_handler::list_ai_models,
        settings_handler::get_ai_usage,
        settings_handler::test_ai_connection,
        user_ai_handler::get_my_ai_settings,
        user_ai_handler::update_my_ai_settings,
        user_ai_handler::clear_my_ai_settings,
        user_ai_handler::list_my_ai_providers,
        user_ai_handler::list_my_ai_models,
        user_ai_handler::get_my_ai_usage,
        user_ai_handler::test_my_ai_connection,
        cloud_handler::list_cloud_providers,
        cloud_handler::start_cloud_oauth,
        cloud_handler::exchange_cloud_oauth,
        cloud_handler::create_cloud_picker_session,
        cloud_handler::test_cloud_connection,
        cloud_handler::disconnect_cloud,
        cloud_handler::list_cloud_files,
        cloud_handler::import_rom_from_cloud,
        webdav_import::list_cloud_imports,
        webdav_export::list_cloud_exports,
        cloud_handler::export_build_to_cloud,
        webdav_handler::connect_webdav,
        events_handler::sse_events,
    ),
    components(schemas(
        ErrorBody,
        ErrorCode,
        ErrorParam,
        User,
        UserRole,
        ConsoleId,
        ConsoleInfo,
        FirmwareKeysCheck,
        FirmwareKeysStatus,
        GameStatus,
        TargetOs,
        GpuVendor,
        TargetOsFlags,
        BuildArtifact,
        GameRepoInfo,
        PlatformRepoStatus,
        PlatformRepoAssignment,
        UpstreamSocialLink,
        UpstreamContributor,
        UpstreamFundingLink,
        UpstreamAuthor,
        UpstreamProjectMetadata,
        BuildStrategy,
        ProjectCandidate,
        PlatformVerdict,
        JobLog,
        LanguageInfo,
        LanguageBundle,
        BuildLogInfo,
        DownloadLink,
        BuildMetrics,
        Game,
        BlackoutWindow,
        AiProviderId,
        AiTransportMode,
        AiConfigMode,
        BuildCacheMode,
        AiProviderInfo,
        AiConfig,
        UserAiSettingsResponse,
        AiModelsResponse,
        AiUsageResponse,
        AppSettings,
        ApiToken,
        CreateApiTokenRequest,
        CreateApiTokenResponse,
        api_tokens_handler::ApiTokenRevokedResponse,
        CloudProviderId,
        CloudOAuthMode,
        CloudPickerSession,
        StorageBackendMode,
        CloudConfig,
        CloudProviderInfo,
        CloudFileEntry,
        CloudExport,
        CloudExportResult,
        OpenCodeModelsResponse,
        OpenCodeQuotaWindow,
        OpenCodeLocalStats,
        OpenCodeUsageResponse,
        StorageStats,
        ServerStatus,
        UploadSession,
        AiConnectionTest,
        auth_handler::HealthResponse,
        auth_handler::AuthStatusResponse,
        auth_handler::SetupRequest,
        auth_handler::LoginRequest,
        auth_handler::AuthResponse,
        auth_handler::ChangePasswordRequest,
        auth_handler::OkResponse,
        users_handler::CreateUserRequest,
        users_handler::UpdateUserRequest,
        users_handler::DeletedResponse,
        consoles_handler::VerifyKeysJsonRequest,
        consoles_handler::DetectConsoleRequest,
        ConsoleDetection,
        DetectionConfidence,
        DetectionSignal,
        DetectionSignalKind,
        games_handler::UpdateGameRequest,
        games_handler::RecompileRequest,
        games_handler::GameDeletedResponse,
        upload_handler::CreateUploadRequest,
        upload_handler::CompleteUploadRequest,
        NewGameResponse,
        upload_handler::CancelUploadResponse,
        settings_handler::UpdateSettingsRequest,
        settings_handler::TestOpenCodeRequest,
        settings_handler::TestAiRequest,
        user_ai_handler::UpdateUserAiRequest,
        cloud_handler::CloudStatusResponse,
        cloud_handler::CloudOAuthStartRequest,
        cloud_handler::CloudOAuthStartResponse,
        cloud_handler::CloudOAuthExchangeRequest,
        cloud_handler::CloudTestResponse,
        cloud_handler::CloudImportRomRequest,
        cloud_handler::CloudExportBuildRequest,
        webdav_handler::WebdavConnectRequest,
        webdav_handler::WebdavConnectResponse,
        webdav_handler::WebdavMissingIdAction,
        WebdavConfig,
        WebdavInfo,
        WebdavTestStep,
        CloudImport,
        CloudImportStatus,
        CloudImportStep,
        CodedError,
    )),
    tags(
        (name = "System", description = "Health, runtime status, and OpenAPI schema"),
        (name = "Auth", description = "Authentication and initial admin setup"),
        (name = "Users", description = "Role-based user account administration"),
        (name = "API Tokens", description = "Admin-bound API tokens for headless automation and MCP clients"),
        (name = "MCP", description = "Built-in Model Context Protocol Streamable HTTP server"),
        (name = "Consoles", description = "Console adapters and auxiliary keys"),
        (name = "Games", description = "Game library, covers, discovery, and recompilation"),
        (name = "Uploads", description = "Resumable multi-GB chunked uploads"),
        (name = "Downloads", description = "Portable build archive streaming"),
        (name = "Settings", description = "OpenCode AI, performance, quiet hours, and targets"),
        (name = "User AI", description = "Per-user personal AI agent configuration, models, usage, and connectivity testing"),
        (name = "Cloud", description = "Modular cloud storage (Google Drive, future Dropbox/OneDrive) with AES-256 ZIP"),
        (name = "Events", description = "Real-time Server-Sent Events stream")
    ),
    modifiers(&ErrorResponses)
)]
pub struct ApiDoc;

async fn openapi_json() -> Json<utoipa::openapi::OpenApi> {
    let mut doc = ApiDoc::openapi();
    doc.info.version = APP_VERSION.to_string();
    Json(doc)
}

pub fn build_router(state: AppState) -> Router {
    let chunk_upload_route = Router::new()
        .route("/api/v1/uploads/{id}", patch(upload_handler::upload_chunk))
        .layer(DefaultBodyLimit::max(upload_handler::MAX_CHUNK_SIZE + 1024));

    let media_upload_routes = Router::new()
        .route(
            "/api/v1/games/{id}/cover",
            post(games_handler::upload_cover),
        )
        .route(
            "/api/v1/consoles/{id}/keys",
            post(consoles_handler::upload_console_keys),
        )
        .layer(DefaultBodyLimit::max(16 * 1024 * 1024));

    let cors = CorsLayer::new()
        .allow_origin(Any)
        .allow_methods(Any)
        .allow_headers(Any)
        // Not readable by a web app on another origin unless it is listed
        .expose_headers([RETRY_AFTER]);

    Router::new()
        // System & OpenAPI
        .route("/api/v1/health", get(auth_handler::health))
        .route("/api/v1/openapi.json", get(openapi_json))
        .route("/api/v1/i18n/languages", get(i18n_handler::list_languages))
        .route("/api/v1/i18n/{code}", get(i18n_handler::get_language_bundle))
        .route(
            "/api/v1/server/status",
            get(settings_handler::get_server_status),
        )
        // Auth
        .route("/api/v1/auth/status", get(auth_handler::auth_status))
        .route("/api/v1/auth/setup", post(auth_handler::setup))
        .route("/api/v1/auth/login", post(auth_handler::login))
        .route("/api/v1/auth/me", get(auth_handler::me))
        .route(
            "/api/v1/auth/change-password",
            post(auth_handler::change_password),
        )
        // Users (ADMIN)
        .route(
            "/api/v1/users",
            get(users_handler::list_users).post(users_handler::create_user),
        )
        .route(
            "/api/v1/users/{id}",
            patch(users_handler::update_user).delete(users_handler::delete_user),
        )
        // Admin API tokens & Streamable HTTP MCP server
        .route(
            "/api/v1/api-tokens",
            get(api_tokens_handler::list_api_tokens).post(api_tokens_handler::create_api_token),
        )
        .route(
            "/api/v1/api-tokens/{id}",
            delete(api_tokens_handler::revoke_api_token),
        )
        .route(
            "/api/v1/mcp",
            post(mcp_handler::mcp_post)
                .get(mcp_handler::mcp_get)
                .delete(mcp_handler::mcp_delete),
        )
        // Consoles
        .route("/api/v1/consoles", get(consoles_handler::list_consoles))
        .route(
            "/api/v1/consoles/detect",
            post(consoles_handler::detect_archive_console)
                .layer(DefaultBodyLimit::max(consoles_handler::MAX_DETECTION_BODY)),
        )
        .route(
            "/api/v1/consoles/{id}/firmware",
            post(consoles_handler::upload_console_firmware)
                .delete(consoles_handler::delete_console_firmware)
                .layer(DefaultBodyLimit::max(consoles_handler::MAX_FIRMWARE_BODY)),
        )
        // Games
        .route("/api/v1/games", get(games_handler::list_games))
        .route(
            "/api/v1/games/{id}",
            get(games_handler::get_game)
                .patch(games_handler::update_game)
                .delete(games_handler::delete_game),
        )
        .route("/api/v1/games/{id}/cover", get(games_handler::get_cover))
        .route(
            "/api/v1/games/{id}/cover/fetch",
            post(games_handler::fetch_online_cover),
        )
        .route(
            "/api/v1/games/{id}/search",
            post(games_handler::search_game_projects),
        )
        .route(
            "/api/v1/games/{id}/projects/refresh",
            post(games_handler::refresh_game_projects),
        )
        .route(
            "/api/v1/games/{id}/recompile",
            post(games_handler::recompile_game),
        )
        .route(
            "/api/v1/games/{id}/cancel",
            post(games_handler::cancel_game_build),
        )
        .route(
            "/api/v1/games/{id}/pending-uploads/retry",
            post(games_handler::retry_pending_uploads),
        )
        .route(
            "/api/v1/games/{id}/pending-uploads/{upload_id}",
            delete(games_handler::discard_pending_upload),
        )
        .route(
            "/api/v1/games/{id}/builds/{build_id}",
            delete(games_handler::delete_build),
        )
        .route(
            "/api/v1/games/{id}/build-logs",
            get(build_logs_handler::list_build_logs),
        )
        .route(
            "/api/v1/games/{id}/build-logs/{log_id}",
            get(build_logs_handler::download_build_log)
                .post(build_logs_handler::create_build_log_link),
        )
        .route(
            "/api/v1/games/{id}/download",
            get(downloads_handler::download_build).post(downloads_handler::create_download_link),
        )
        .route(
            "/api/v1/games/{id}/export-cloud",
            post(cloud_handler::export_build_to_cloud),
        )
        // Cloud Storage (Google Drive + modular future providers)
        .route("/api/v1/cloud/providers", get(cloud_handler::list_cloud_providers))
        .route("/api/v1/cloud/oauth/start", post(cloud_handler::start_cloud_oauth))
        .route("/api/v1/cloud/oauth/exchange", post(cloud_handler::exchange_cloud_oauth))
        .route("/api/v1/cloud/picker-session", post(cloud_handler::create_cloud_picker_session))
        .route("/api/v1/cloud/webdav/connect", post(webdav_handler::connect_webdav))
        .route("/api/v1/cloud/test", post(cloud_handler::test_cloud_connection))
        .route("/api/v1/cloud/disconnect", post(cloud_handler::disconnect_cloud))
        .route("/api/v1/cloud/files", get(cloud_handler::list_cloud_files))
        .route("/api/v1/cloud/import-rom", post(cloud_handler::import_rom_from_cloud))
        .route("/api/v1/cloud/imports", get(webdav_import::list_cloud_imports))
        .route("/api/v1/cloud/exports", get(webdav_export::list_cloud_exports))
        // Chunked uploads
        .route("/api/v1/uploads", get(upload_handler::list_uploads).post(upload_handler::create_upload))
        .route(
            "/api/v1/uploads/{id}/complete",
            post(upload_handler::complete_upload),
        )
        .route("/api/v1/uploads/{id}", delete(upload_handler::cancel_upload))
        // Settings (ADMIN)
        .route(
            "/api/v1/settings",
            get(settings_handler::get_settings).put(settings_handler::update_settings),
        )
        .route(
            "/api/v1/settings/opencode-models",
            get(settings_handler::list_opencode_models),
        )
        .route(
            "/api/v1/settings/opencode-usage",
            get(settings_handler::get_opencode_usage),
        )
        .route(
            "/api/v1/settings/test-opencode",
            post(settings_handler::test_opencode),
        )
        .route(
            "/api/v1/settings/ai/providers",
            get(settings_handler::list_ai_providers),
        )
        .route(
            "/api/v1/settings/ai/models",
            get(settings_handler::list_ai_models),
        )
        .route(
            "/api/v1/settings/ai/usage",
            get(settings_handler::get_ai_usage),
        )
        .route(
            "/api/v1/settings/ai/test",
            post(settings_handler::test_ai_connection),
        )
        // Per-user personal AI settings (AuthUser)
        .route(
            "/api/v1/me/ai",
            get(user_ai_handler::get_my_ai_settings)
                .put(user_ai_handler::update_my_ai_settings)
                .delete(user_ai_handler::clear_my_ai_settings),
        )
        .route(
            "/api/v1/me/ai/providers",
            get(user_ai_handler::list_my_ai_providers),
        )
        .route(
            "/api/v1/me/ai/models",
            get(user_ai_handler::list_my_ai_models),
        )
        .route(
            "/api/v1/me/ai/usage",
            get(user_ai_handler::get_my_ai_usage),
        )
        .route(
            "/api/v1/me/ai/test",
            post(user_ai_handler::test_my_ai_connection),
        )
        // Live SSE
        .route("/api/v1/events", get(events_handler::sse_events))
        // Merge larger-limit upload routes
        .merge(chunk_upload_route)
        .merge(media_upload_routes)
        .layer(cors)
        .layer(TraceLayer::new_for_http().make_span_with(request_span))
        .with_state(state)
}

/// Without the query of the request, which can have the ticket of a download.
fn request_span<B>(request: &Request<B>) -> Span {
    tracing::debug_span!("request", method = %request.method(), path = request.uri().path())
}
