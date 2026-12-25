use std::net::SocketAddr;

use recompilerr_server::api::router::build_router;
use recompilerr_server::config::{ServerConfig, APP_VERSION};
use recompilerr_server::di::app_state::AppState;
use recompilerr_server::util::app_logger;

/// Without arguments this is the server. The same image also runs the containers of the isolated
/// builds, which have their own commands.
fn main() {
    if let Some(command) = std::env::args().nth(1) {
        if let Err(err) = run_command(&command) {
            eprintln!("{}: {}", command, err);
            std::process::exit(1);
        }
        return;
    }
    run_server();
}

#[cfg(target_os = "linux")]
fn run_command(command: &str) -> Result<(), String> {
    use recompilerr_server::engine::worker::{build_job, egress_proxy, supervisor};

    let worker_dir = std::env::var_os("RECOMPILERR_WORKER_DIR").unwrap_or("/worker".into());
    let worker_dir = std::path::Path::new(&worker_dir);
    match command {
        "build-worker" => supervisor::run(worker_dir),
        supervisor::JOB_COMMAND => build_job::run(worker_dir),
        "egress-proxy" => {
            app_logger::init_console_logger();
            tokio::runtime::Runtime::new()
                .map_err(|e| e.to_string())?
                .block_on(egress_proxy::run())
        }
        _ => Err("unknown command. Use build-worker, egress-proxy, or none for the server".into()),
    }
}

#[cfg(not(target_os = "linux"))]
fn run_command(_command: &str) -> Result<(), String> {
    Err("commands are only available on Linux".to_string())
}

#[tokio::main]
async fn run_server() {
    let config = match ServerConfig::from_env() {
        Ok(cfg) => cfg,
        Err(err) => {
            eprintln!("Fatal configuration error: {}", err);
            std::process::exit(1);
        }
    };

    let _log_guard = match app_logger::init_logger(&config.logs_dir()) {
        Ok(guard) => guard,
        Err(err) => {
            eprintln!("Fatal logger initialization error: {}", err);
            std::process::exit(1);
        }
    };

    app_logger::info(
        "main",
        &format!(
            "starting recompilerr-server v{} on {}:{} (data_dir={}, runner={}, simulate={}, demo_seed={})",
            APP_VERSION,
            config.host,
            config.port,
            config.data_dir.display(),
            config.build_runner,
            config.simulate_pipeline,
            config.demo_seed,
        ),
    );

    app_logger::info(
        "main",
        &format!(
            "login limits={:?} trusted_proxies={:?}",
            config.login_limits, config.trusted_proxies
        ),
    );

    let bind_addr = format!("{}:{}", config.host, config.port);

    let state = match AppState::from_config(config).await {
        Ok(st) => st,
        Err(err) => {
            app_logger::error("main", &format!("failed to initialize application state: {}", err));
            std::process::exit(1);
        }
    };

    let app = build_router(state);

    let listener = match tokio::net::TcpListener::bind(&bind_addr).await {
        Ok(l) => l,
        Err(err) => {
            app_logger::error("main", &format!("failed to bind {}: {}", bind_addr, err));
            std::process::exit(1);
        }
    };

    let local_addr: SocketAddr = listener
        .local_addr()
        .unwrap_or_else(|_| SocketAddr::from(([127, 0, 0, 1], 8080)));
    app_logger::info(
        "main",
        &format!("listening on http://{} (OpenAPI: http://{}/api/v1/openapi.json)", local_addr, local_addr),
    );

    if let Err(err) = axum::serve(listener, app.into_make_service_with_connect_info::<SocketAddr>())
        .with_graceful_shutdown(shutdown_signal())
        .await
    {
        app_logger::error("main", &format!("server exited with error: {}", err));
        std::process::exit(1);
    }
}

async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };

    #[cfg(unix)]
    let terminate = async {
        if let Ok(mut sigterm) =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        {
            sigterm.recv().await;
        }
    };

    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        _ = ctrl_c => {},
        _ = terminate => {},
    }

    app_logger::info("shutdown_signal", "graceful shutdown initiated");
}
