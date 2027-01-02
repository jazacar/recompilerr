//! Unit, security, scheduler, and SSE RBAC tests for real-time build CPU metrics (#92).

#[allow(dead_code)]
mod fakes;

use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use axum::body::{Body, BodyDataStream};
use axum::http::{Method, Request, StatusCode};
use chrono::Utc;
use futures::StreamExt;
use http_body_util::BodyExt;
use recompilerr_server::api::router::build_router;
use recompilerr_server::config::ServerConfig;
use recompilerr_server::data::model::build_metrics::BuildMetrics;
use recompilerr_server::data::model::game::Game;
use recompilerr_server::data::model::game_status::GameStatus;
use recompilerr_server::data::model::sse_event::SseEvent;
use recompilerr_server::data::repo::game_repository::GameRepository;
use recompilerr_server::di::app_state::AppState;
use recompilerr_server::engine::builder::build_runner::{
    BuildOutput, BuildProgress, BuildRequest, BuildRunner, LocalSubprocessRunner,
};
use recompilerr_server::engine::console::console_registry::ConsoleRegistry;
use recompilerr_server::util::cpu_usage::{
    compute_cpu_cores_used, cores_to_milli_cores, parse_cgroup_v1_cpuacct_usage_usec,
    parse_cgroup_v2_cpu_stat, parse_proc_self_cgroup_v2_rel_path, parse_proc_stat_cpu,
    ticks_to_usec, ProcStatCpu,
};
use serde_json::{json, Value};
use tempfile::TempDir;
use tokio::sync::mpsc;
use tower::ServiceExt;

use crate::fakes::fake_ai_provider::FakeAiProvider;
use crate::fakes::fake_artifact_repository::FakeArtifactRepository;
use crate::fakes::fake_game_repository::FakeGameRepository;
use crate::fakes::fake_settings_repository::FakeSettingsRepository;
use crate::fakes::fake_user_repository::FakeUserRepository;

#[test]
fn test_parse_cgroup_v2_cpu_stat() {
    let sample = "\
usage_usec 123456789
user_usec 100000000
system_usec 23456789
nr_periods 100
nr_throttled 5
throttled_usec 50000
";
    assert_eq!(parse_cgroup_v2_cpu_stat(sample), Some(123_456_789));
    assert_eq!(parse_cgroup_v2_cpu_stat("user_usec 100\n"), None);
    assert_eq!(parse_cgroup_v2_cpu_stat("usage_usec not_a_number\n"), None);
    assert_eq!(parse_cgroup_v2_cpu_stat(""), None);
}

#[test]
fn test_parse_proc_self_cgroup_v2_rel_path() {
    assert_eq!(parse_proc_self_cgroup_v2_rel_path("0::/\n"), Some(""));
    assert_eq!(
        parse_proc_self_cgroup_v2_rel_path("0::/docker/abcdef123456\n"),
        Some("docker/abcdef123456")
    );
    assert_eq!(
        parse_proc_self_cgroup_v2_rel_path("1:cpu:/old\n0::/system.slice/worker.scope\n"),
        Some("system.slice/worker.scope")
    );
    assert_eq!(parse_proc_self_cgroup_v2_rel_path("0::/../../etc/passwd\n"), None);
    assert_eq!(parse_proc_self_cgroup_v2_rel_path("1:cpu:/legacy\n"), None);
}

#[test]
fn test_parse_cgroup_v1_cpuacct_usage_usec() {
    assert_eq!(parse_cgroup_v1_cpuacct_usage_usec("987654321000\n"), Some(987_654_321));
    assert_eq!(parse_cgroup_v1_cpuacct_usage_usec("500"), Some(0));
    assert_eq!(parse_cgroup_v1_cpuacct_usage_usec("invalid"), None);
    assert_eq!(parse_cgroup_v1_cpuacct_usage_usec(""), None);
}

#[test]
fn test_parse_proc_stat_cpu() {
    // Process name containing spaces and nested parentheses
    let line = "4242 (clang++ (v18) worker) R 100 200 200 0 -1 4194304 10 0 0 0 125 45 300 80 20 0 4 0 99999 0";
    let parsed = parse_proc_stat_cpu(line).expect("valid /proc/pid/stat");
    assert_eq!(
        parsed,
        ProcStatCpu {
            ppid: 100,
            pgrp: 200,
            utime: 125,
            stime: 45,
            cutime: 300,
            cstime: 80,
        }
    );
    assert_eq!(parsed.self_ticks(), 170);
    assert_eq!(parsed.total_ticks(), 550);

    // Zombies and dead processes return None
    let zombie = "4243 (sh) Z 100 200 200 0 -1 0 0 0 0 0 10 5 0 0 20 0 1 0 100 0";
    assert_eq!(parse_proc_stat_cpu(zombie), None);
    let dead = "4244 (sh) X 100 200 200 0 -1 0 0 0 0 0 10 5 0 0 20 0 1 0 100 0";
    assert_eq!(parse_proc_stat_cpu(dead), None);

    // Malformed / truncated lines
    assert_eq!(parse_proc_stat_cpu("not a stat line"), None);
    assert_eq!(parse_proc_stat_cpu("12 (sh) R 1 2"), None);
}

#[test]
fn test_delta_math_ticks_and_clamping() {
    assert_eq!(ticks_to_usec(250, 100), 2_500_000);
    assert_eq!(ticks_to_usec(100, 0), 0);
    assert_eq!(ticks_to_usec(u64::MAX, 100), u64::MAX);

    // 6.2M usec across 2.0s => 3.1 cores
    let cores = compute_cpu_cores_used(1_000_000, 7_200_000, 2.0);
    assert!((cores - 3.1).abs() < 0.001, "got {cores}");
    assert_eq!(cores_to_milli_cores(cores), 3100);

    // Regression / zero / negative / non-finite intervals return 0.0
    assert_eq!(compute_cpu_cores_used(5_000_000, 4_000_000, 2.0), 0.0);
    assert_eq!(compute_cpu_cores_used(0, 1_000_000, 0.0), 0.0);
    assert_eq!(compute_cpu_cores_used(0, 1_000_000, -1.0), 0.0);
    assert_eq!(compute_cpu_cores_used(0, 1_000_000, f64::NAN), 0.0);
    assert_eq!(compute_cpu_cores_used(0, 1_000_000, f64::INFINITY), 0.0);

    // cores_to_milli_cores safety
    assert_eq!(cores_to_milli_cores(-1.0), 0);
    assert_eq!(cores_to_milli_cores(f32::NAN), 0);
    assert_eq!(cores_to_milli_cores(f32::INFINITY), 0);
    assert_eq!(cores_to_milli_cores(1e20), u32::MAX);

    // BuildMetrics::from_cores clamping and NaN/Inf/zero safety
    let normal = BuildMetrics::from_cores("g1", 3.12, 4);
    assert_eq!(normal.game_id, "g1");
    assert_eq!(normal.cpu_cores_assigned, 4);
    assert_eq!(normal.cpu_cores_used, 3.12);
    assert_eq!(normal.cpu_percent, 78.0);

    let clamped_high = BuildMetrics::from_cores("g1", 12.5, 4);
    assert_eq!(clamped_high.cpu_cores_used, 4.0);
    assert_eq!(clamped_high.cpu_percent, 100.0);

    for bad in [-5.0, -0.0, f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        let m = BuildMetrics::from_cores("g1", bad, 4);
        assert_eq!(m.cpu_cores_used, 0.0);
        assert_eq!(m.cpu_percent, 0.0);
        assert!(!m.cpu_cores_used.is_sign_negative());
        assert!(!m.cpu_percent.is_sign_negative());
    }

    // Zero assigned cores safely normalizes to 1
    let zero_assigned = BuildMetrics::from_cores("g1", 0.5, 0);
    assert_eq!(zero_assigned.cpu_cores_assigned, 1);
    assert_eq!(zero_assigned.cpu_cores_used, 0.5);
    assert_eq!(zero_assigned.cpu_percent, 50.0);

    // BuildMetrics::from_milli_cores overflow / clamping
    let huge = BuildMetrics::from_milli_cores("g1", u32::MAX, 4);
    assert_eq!(huge.cpu_cores_assigned, 4);
    assert_eq!(huge.cpu_cores_used, 4.0);
    assert_eq!(huge.cpu_percent, 100.0);
}

fn sample_game(id: &str) -> Game {
    let now = Utc::now().to_rfc3339();
    serde_json::from_value(json!({
        "id": id,
        "console_id": "switch",
        "title": "Metrics Game",
        "initials": "MG",
        "title_id": "0100000000010000",
        "rom_size_bytes": 0,
        "status": "queued",
        "progress": 0,
        "phase_index": 0,
        "has_build": false,
        "latest_build_size_bytes": 0,
        "os_ready": { "windows": false, "linux": false, "steamdeck": false, "macos": false },
        "repo": {
            "name": "sample/project",
            "url": "",
            "commit_hash": "abc1234",
            "version": "v1.0.0"
        },
        "strategy": { "deps": "", "command": "make", "packaging": "" },
        "improvements": [],
        "builds": [],
        "logs": [],
        "created_at": now,
        "updated_at": now
    }))
    .unwrap()
}

/// Emits CPU metrics silently without printing any build output, allowing us to assert
/// that telemetry ticks neither write to SQLite nor reset stall detection.
struct SilentMetricsRunner {
    ticks: usize,
    tick_interval: Duration,
}

#[async_trait]
impl BuildRunner for SilentMetricsRunner {
    fn mode_name(&self) -> &'static str {
        "local"
    }

    async fn run_build(
        &self,
        req: BuildRequest,
        _progress_tx: mpsc::Sender<BuildProgress>,
    ) -> Result<BuildOutput, String> {
        for i in 0..self.ticks {
            if let Some(tx) = &req.metrics_tx {
                let cores = ((i % 4) as f32 + 0.5).min(req.cpu_cores as f32);
                let _ = tx.try_send(BuildMetrics::from_cores(&req.game_id, cores, req.cpu_cores));
            }
            tokio::time::sleep(self.tick_interval).await;
        }
        Err("stopped after telemetry test".to_string())
    }
}

#[tokio::test]
async fn test_metrics_never_write_to_sqlite_or_reset_stall_detection() {
    // 1. With no stall warning configured, 15 metrics ticks cause ZERO progress DB writes.
    let tmp = TempDir::new().unwrap();
    let mut cfg = ServerConfig::for_temp_dir(tmp.path(), false).unwrap();
    cfg.build_stall_warning = None;
    let game_repo = Arc::new(FakeGameRepository::new());
    let state = AppState::from_parts(
        Arc::new(cfg),
        Arc::new(FakeUserRepository::new()),
        Arc::clone(&game_repo) as Arc<dyn GameRepository>,
        Arc::new(FakeArtifactRepository::new()),
        Arc::new(FakeSettingsRepository::default()),
        Arc::new(ConsoleRegistry::new_default()),
        Arc::new(FakeAiProvider::found()),
        Arc::new(SilentMetricsRunner { ticks: 15, tick_interval: Duration::from_millis(2) }),
    );
    game_repo.upsert(&sample_game("g-nowrite")).await.unwrap();
    let mut sse_rx = state.sse_tx.subscribe();
    state.scheduler.execute_build_job("g-nowrite".to_string()).await;

    let mut received_metrics = Vec::new();
    while let Ok(ev) = sse_rx.try_recv() {
        if let SseEvent::BuildMetrics(m) = ev {
            received_metrics.push(m);
        }
    }
    assert_eq!(received_metrics.len(), 15, "all ephemeral metrics must reach SSE");
    assert_eq!(
        game_repo.progress_writes.load(Ordering::SeqCst),
        0,
        "CPU metrics must NEVER trigger SQLite progress writes"
    );

    // 2. With a short stall threshold, continuous CPU metrics MUST NOT prevent `stalled_since`.
    let tmp_stall = TempDir::new().unwrap();
    let mut cfg_stall = ServerConfig::for_temp_dir(tmp_stall.path(), false).unwrap();
    cfg_stall.build_stall_warning = Some(Duration::from_millis(60));
    let game_repo_stall = Arc::new(FakeGameRepository::new());
    let state_stall = AppState::from_parts(
        Arc::new(cfg_stall),
        Arc::new(FakeUserRepository::new()),
        Arc::clone(&game_repo_stall) as Arc<dyn GameRepository>,
        Arc::new(FakeArtifactRepository::new()),
        Arc::new(FakeSettingsRepository::default()),
        Arc::new(ConsoleRegistry::new_default()),
        Arc::new(FakeAiProvider::found()),
        Arc::new(SilentMetricsRunner { ticks: 12, tick_interval: Duration::from_millis(20) }),
    );
    game_repo_stall.upsert(&sample_game("g-stall")).await.unwrap();
    let mut stall_rx = state_stall.sse_tx.subscribe();
    state_stall.scheduler.execute_build_job("g-stall".to_string()).await;

    let mut saw_stall_event = false;
    let mut saw_metrics_after_stall = false;
    while let Ok(ev) = stall_rx.try_recv() {
        match ev {
            SseEvent::GameUpdated(g) if g.stalled_since.is_some() => {
                saw_stall_event = true;
            }
            SseEvent::BuildMetrics(_) if saw_stall_event => {
                saw_metrics_after_stall = true;
            }
            _ => {}
        }
    }
    assert!(
        saw_stall_event,
        "stall warning must still fire even when CPU metrics arrive every 20ms"
    );
    assert!(
        saw_metrics_after_stall,
        "metrics continued streaming while the build stayed stalled"
    );
    let final_game = game_repo_stall.find_by_id("g-stall").await.unwrap().unwrap();
    assert!(
        final_game.logs.iter().any(|l| l.msg.contains("No build output")),
        "stall log entry must be recorded"
    );
}

#[tokio::test]
async fn test_simulated_pipeline_emits_synthetic_cpu_metrics() {
    let tmp = TempDir::new().unwrap();
    let cfg = ServerConfig::for_temp_dir(tmp.path(), true).unwrap();
    let game_repo = Arc::new(FakeGameRepository::new());
    let state = AppState::from_parts(
        Arc::new(cfg),
        Arc::new(FakeUserRepository::new()),
        Arc::clone(&game_repo) as Arc<dyn GameRepository>,
        Arc::new(FakeArtifactRepository::new()),
        Arc::new(FakeSettingsRepository::default()),
        Arc::new(ConsoleRegistry::new_default()),
        Arc::new(FakeAiProvider::found()),
        Arc::new(LocalSubprocessRunner),
    );
    game_repo.upsert(&sample_game("g-sim")).await.unwrap();
    let mut sse_rx = state.sse_tx.subscribe();
    state.scheduler.execute_build_job("g-sim".to_string()).await;

    let mut metrics = Vec::new();
    while let Ok(ev) = sse_rx.try_recv() {
        if let SseEvent::BuildMetrics(m) = ev {
            metrics.push(m);
        }
    }
    assert!(metrics.len() >= 4, "expected synthetic CPU samples, got {}", metrics.len());
    for m in &metrics {
        assert_eq!(m.game_id, "g-sim");
        assert!(m.cpu_percent >= 40.0 && m.cpu_percent <= 95.0, "unexpected {:?}", m);
        assert!(m.cpu_cores_used > 0.0 && m.cpu_cores_used <= m.cpu_cores_assigned as f32);
    }
    let final_game = game_repo.find_by_id("g-sim").await.unwrap().unwrap();
    assert_eq!(final_game.status, GameStatus::Ready);
}

async fn send_json(
    app: &axum::Router,
    method: Method,
    uri: &str,
    token: Option<&str>,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let mut builder = Request::builder().method(method).uri(uri);
    if let Some(t) = token {
        builder = builder.header("authorization", format!("Bearer {t}"));
    }
    let req = if let Some(json_body) = body {
        builder = builder.header("content-type", "application/json");
        builder
            .body(Body::from(serde_json::to_vec(&json_body).unwrap()))
            .unwrap()
    } else {
        builder.body(Body::empty()).unwrap()
    };
    let resp = app.clone().oneshot(req).await.unwrap();
    let status = resp.status();
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    let parsed = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    (status, parsed)
}

async fn next_sse_event(events: &mut BodyDataStream) -> (String, Value) {
    let chunk = tokio::time::timeout(Duration::from_secs(5), events.next()).await;
    let text = String::from_utf8(chunk.unwrap().unwrap().unwrap().to_vec()).unwrap();
    let field = |name: &str| text.lines().find_map(|l| l.strip_prefix(name)).unwrap().trim();
    (field("event:").to_string(), serde_json::from_str(field("data:")).unwrap())
}

#[tokio::test]
async fn test_sse_build_metrics_rbac_and_openapi_schema() {
    let tmp = TempDir::new().unwrap();
    let cfg = ServerConfig::for_temp_dir(tmp.path(), true).unwrap();
    let state = AppState::from_config(cfg).await.unwrap();
    let app = build_router(state.clone());

    // Setup admin and standard USER
    let (st, admin_setup) = send_json(
        &app,
        Method::POST,
        "/api/v1/auth/setup",
        None,
        Some(json!({ "username": "admin", "password": "AdminPassword123!" })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let admin_token = admin_setup["token"].as_str().unwrap().to_string();

    let (st, _) = send_json(
        &app,
        Method::POST,
        "/api/v1/users",
        Some(&admin_token),
        Some(json!({
            "username": "player",
            "display_name": "Player",
            "password": "PlayerPassword123!",
            "role": "USER"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let (st, user_login) = send_json(
        &app,
        Method::POST,
        "/api/v1/auth/login",
        None,
        Some(json!({ "username": "player", "password": "PlayerPassword123!" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let user_token = user_login["token"].as_str().unwrap().to_string();

    // Open SSE streams for both roles
    let open_sse = |token: String| {
        let app = app.clone();
        async move {
            let req = Request::get(format!("/api/v1/events?token={token}"))
                .body(Body::empty())
                .unwrap();
            let resp = app.oneshot(req).await.unwrap();
            assert_eq!(resp.status(), StatusCode::OK);
            resp.into_body().into_data_stream()
        }
    };
    let mut admin_stream = open_sse(admin_token.clone()).await;
    let mut user_stream = open_sse(user_token).await;

    // Drain initial server_status on both streams
    assert_eq!(next_sse_event(&mut admin_stream).await.0, "server_status");
    assert_eq!(next_sse_event(&mut user_stream).await.0, "server_status");

    // Emit BuildMetrics followed by a sentinel ServerStatus
    let sample = BuildMetrics::from_cores("game-42", 3.12, 4);
    state.sse_tx.send(SseEvent::BuildMetrics(sample)).unwrap();
    state.scheduler.broadcast_server_status().await;

    // ADMIN receives build_metrics first, then sentinel server_status
    let (ev_name, payload) = next_sse_event(&mut admin_stream).await;
    assert_eq!(ev_name, "build_metrics");
    assert_eq!(payload["game_id"], "game-42");
    assert_eq!(payload["cpu_percent"], 78.0);
    assert_eq!(payload["cpu_cores_used"], 3.12);
    assert_eq!(payload["cpu_cores_assigned"], 4);
    assert_eq!(next_sse_event(&mut admin_stream).await.0, "server_status");

    // Regular USER skips build_metrics and receives ONLY the sentinel server_status
    let (user_ev, _) = next_sse_event(&mut user_stream).await;
    assert_eq!(
        user_ev, "server_status",
        "regular USER must NEVER receive build_metrics over SSE"
    );

    // OpenAPI schema exposes BuildMetrics with all required fields
    let (st, openapi) = send_json(&app, Method::GET, "/api/v1/openapi.json", None, None).await;
    assert_eq!(st, StatusCode::OK);
    let schema = &openapi["components"]["schemas"]["BuildMetrics"];
    assert!(schema.is_object(), "BuildMetrics schema missing from OpenAPI: {openapi}");
    for field in ["game_id", "cpu_percent", "cpu_cores_used", "cpu_cores_assigned"] {
        assert!(
            schema["properties"][field].is_object(),
            "missing BuildMetrics field `{field}` in OpenAPI schema"
        );
    }
}

#[cfg(target_os = "linux")]
mod worker_metrics_security {
    use std::os::unix::fs::MetadataExt;
    use std::time::Duration;

    use recompilerr_server::data::model::build_metrics::BuildMetrics;
    use recompilerr_server::data::model::target_os::TargetOs;
    use recompilerr_server::engine::builder::build_runner::{
        BuildRequest, BuildRunner, LocalSubprocessRunner,
    };
    use recompilerr_server::engine::worker::worker_layout::WorkerLayout;
    use recompilerr_server::engine::worker::worker_message::WorkerMessage;
    use recompilerr_server::engine::worker::worker_runner::WorkerRunner;
    use recompilerr_server::engine::worker::worker_timings::WorkerTimings;
    use tempfile::TempDir;
    use tokio::sync::mpsc;

    use crate::fakes::fake_worker::{FakeBuild, FakeWorker};

    fn make_worker_request(
        tmp: &TempDir,
        game_id: &str,
        cpu_cores: u32,
        metrics_tx: Option<mpsc::Sender<BuildMetrics>>,
    ) -> BuildRequest {
        let rom = tmp.path().join("original.zip");
        std::fs::write(&rom, "rom").unwrap();
        BuildRequest {
            game_id: game_id.to_string(),
            console_id: recompilerr_server::data::model::console_id::ConsoleId::Switch,
            game_title: "Sample Game".to_string(),
            title_id: "0100000000010000".to_string(),
            repo_url: None,
            commit_hash: "abc1234".to_string(),
            version: "v1.0.0".to_string(),
            strategy: None,
            rom_path: Some(rom),
            keys_dir: None,
            firmware_path: None,
            firmware_keys: Default::default(),
            work_dir: tmp.path().join("work"),
            opencode_home: tmp.path().join("opencode"),
            opencode_token: None,
            opencode_model: "opencode/big-pickle".to_string(),
            opencode_fallback_model: "auto".to_string(),
            ai_provider: Default::default(),
            ai_transport: Default::default(),
            target_os: TargetOs::Linux,
            gpu_vendor: None,
            cpu_cores,
            memory_limit_mb: None,
            simulate: false,
            cancel: Default::default(),
            full_log: Default::default(),
            metrics_tx,
        }
    }

    #[tokio::test]
    async fn untrusted_worker_metrics_are_clamped_and_rate_limited() {
        let tmp = TempDir::new().unwrap();
        let meta = std::fs::metadata(tmp.path()).unwrap();
        let layout = WorkerLayout::with_worker(&tmp.path().join("worker"), meta.uid(), meta.gid());
        let timings = WorkerTimings {
            after_exit: Duration::from_millis(20),
            ready: Duration::from_secs(5),
            stop: Duration::from_millis(300),
            clean: Duration::from_secs(5),
            min_metrics_interval: Duration::from_millis(1500),
            ..Default::default()
        };
        let runner = WorkerRunner::new(layout.clone(), timings);
        let worker = FakeWorker::new(layout);
        runner.remove_leftovers().await;
        worker.start();

        // Hostile worker floods 50 huge metrics messages in a single burst
        let mut flood: Vec<WorkerMessage> = (0..50)
            .map(|_| WorkerMessage::Metrics { cpu_milli_cores: u32::MAX })
            .collect();
        flood.push(WorkerMessage::Ended { error: None });
        worker.builds.lock().unwrap().push(FakeBuild::Sends(flood));

        let (prog_tx, mut prog_rx) = mpsc::channel(256);
        let (metrics_tx, mut metrics_rx) = mpsc::channel(256);
        let req = make_worker_request(&tmp, "game-flood", 4, Some(metrics_tx));
        runner.run_build(req, prog_tx).await.unwrap();

        let mut received = Vec::new();
        while let Ok(sample) = metrics_rx.try_recv() {
            received.push(sample);
        }
        assert_eq!(
            received.len(),
            1,
            "50 burst metrics must be rate-limited to 1 sample within 1.5s, got {}",
            received.len()
        );
        assert_eq!(received[0].game_id, "game-flood");
        assert_eq!(received[0].cpu_cores_assigned, 4);
        assert_eq!(received[0].cpu_cores_used, 4.0, "huge milli-cores must clamp to assigned cores");
        assert_eq!(received[0].cpu_percent, 100.0);

        // Metrics must NEVER emit BuildProgress events (only the initial "Preparing" step may appear)
        while let Ok(step) = prog_rx.try_recv() {
            assert!(
                step.label.contains("Preparing"),
                "metrics must not generate progress steps: {:?}",
                step
            );
        }
        runner.finish_job("game-flood").await;
    }

    #[tokio::test]
    async fn worker_forwards_valid_metrics_after_rate_limit_window() {
        let tmp = TempDir::new().unwrap();
        let meta = std::fs::metadata(tmp.path()).unwrap();
        let layout = WorkerLayout::with_worker(&tmp.path().join("worker"), meta.uid(), meta.gid());
        let timings = WorkerTimings {
            after_exit: Duration::from_millis(20),
            ready: Duration::from_secs(5),
            stop: Duration::from_millis(300),
            clean: Duration::from_secs(5),
            min_metrics_interval: Duration::ZERO,
            ..Default::default()
        };
        let runner = WorkerRunner::new(layout.clone(), timings);
        let worker = FakeWorker::new(layout);
        runner.remove_leftovers().await;
        worker.start();

        worker.builds.lock().unwrap().push(FakeBuild::Sends(vec![
            WorkerMessage::Metrics { cpu_milli_cores: 3120 },
            WorkerMessage::Metrics { cpu_milli_cores: 1500 },
            WorkerMessage::Ended { error: None },
        ]));

        let (prog_tx, _prog_rx) = mpsc::channel(256);
        let (metrics_tx, mut metrics_rx) = mpsc::channel(256);
        let req = make_worker_request(&tmp, "game-ok", 4, Some(metrics_tx));
        runner.run_build(req, prog_tx).await.unwrap();

        let mut received = Vec::new();
        while let Ok(sample) = metrics_rx.try_recv() {
            received.push(sample);
        }
        assert_eq!(received.len(), 2);
        assert_eq!(received[0].cpu_cores_used, 3.12);
        assert_eq!(received[0].cpu_percent, 78.0);
        assert_eq!(received[1].cpu_cores_used, 1.5);
        assert_eq!(received[1].cpu_percent, 37.5);
        runner.finish_job("game-ok").await;
    }

    #[tokio::test]
    async fn local_subprocess_runner_samples_live_process_tree_cpu() {
        let tmp = TempDir::new().unwrap();
        let job_dir = tmp.path().join("work/game-local-cpu");
        std::fs::create_dir_all(&job_dir).unwrap();
        // Run for ~2.5s so the 2s process-tree sampler fires at least once, then fail cleanly
        std::fs::write(job_dir.join("Makefile"), "all:\n\t@sleep 2.5 && exit 1\n").unwrap();

        let (prog_tx, _prog_rx) = mpsc::channel(64);
        let (metrics_tx, mut metrics_rx) = mpsc::channel(32);
        let req = BuildRequest {
            game_id: "game-local-cpu".to_string(),
            console_id: recompilerr_server::data::model::console_id::ConsoleId::Switch,
            game_title: "Local CPU Test".to_string(),
            title_id: "0100000000010000".to_string(),
            repo_url: None,
            commit_hash: "abc1234".to_string(),
            version: "v1.0.0".to_string(),
            strategy: None,
            rom_path: None,
            keys_dir: None,
            firmware_path: None,
            firmware_keys: Default::default(),
            work_dir: tmp.path().join("work"),
            opencode_home: tmp.path().join("opencode"),
            opencode_token: None,
            opencode_model: "opencode/big-pickle".to_string(),
            opencode_fallback_model: "auto".to_string(),
            ai_provider: Default::default(),
            ai_transport: Default::default(),
            target_os: TargetOs::Linux,
            gpu_vendor: None,
            cpu_cores: 2,
            memory_limit_mb: None,
            simulate: false,
            cancel: Default::default(),
            full_log: Default::default(),
            metrics_tx: Some(metrics_tx),
        };
        let _ = LocalSubprocessRunner.run_build(req, prog_tx).await;

        let mut samples = Vec::new();
        while let Ok(sample) = metrics_rx.try_recv() {
            samples.push(sample);
        }
        assert!(
            !samples.is_empty(),
            "LocalSubprocessRunner must emit at least one CPU metric sample for a 2.5s build"
        );
        for s in samples {
            assert_eq!(s.game_id, "game-local-cpu");
            assert_eq!(s.cpu_cores_assigned, 2);
            assert!((0.0..=100.0).contains(&s.cpu_percent));
            assert!((0.0..=2.0).contains(&s.cpu_cores_used));
        }
    }
}
