//! The server side of the isolated builds, with a fake worker. `tests/isolation` checks the real one.
#![cfg(target_os = "linux")]

#[allow(dead_code)]
mod fakes;

use std::os::unix::fs::{symlink, MetadataExt, PermissionsExt};
use std::path::Path;
use std::time::Duration;

use recompilerr_server::data::model::job_log::JobLog;
use recompilerr_server::data::model::console_id::ConsoleId;
use recompilerr_server::data::model::target_os::TargetOs;
use recompilerr_server::engine::builder::build_log::BuildLog;
use recompilerr_server::engine::builder::build_runner::{
    create_build_runner, BuildOutput, BuildProgress, BuildRequest, BuildRunner, BUILD_CANCELLED,
};
use recompilerr_server::engine::worker::worker_event::WorkerEvent;
use recompilerr_server::engine::worker::worker_layout::WorkerLayout;
use recompilerr_server::engine::worker::worker_message::WorkerMessage;
use recompilerr_server::engine::worker::worker_runner::WorkerRunner;
use recompilerr_server::engine::worker::worker_timings::WorkerTimings;
use recompilerr_server::util::secret_redactor::SecretRedactor;
use tempfile::TempDir;
use tokio::sync::mpsc;

use fakes::fake_worker::{FakeBuild, FakeWorker};

struct Lab {
    tmp: TempDir,
    layout: WorkerLayout,
    runner: WorkerRunner,
    worker: FakeWorker,
}

impl Lab {
    /// Without a connected worker.
    fn new() -> Self {
        let tmp = TempDir::new().unwrap();
        let meta = std::fs::metadata(tmp.path()).unwrap();
        let layout =
            WorkerLayout::with_worker(&tmp.path().join("worker"), meta.uid(), meta.gid());
        let timings = WorkerTimings {
            after_exit: Duration::from_millis(20),
            ready: Duration::from_secs(5),
            stop: Duration::from_millis(300),
            clean: Duration::from_secs(5),
            ..Default::default()
        };
        let runner = WorkerRunner::new(layout.clone(), timings);
        let worker = FakeWorker::new(layout.clone());
        Self { tmp, layout, runner, worker }
    }

    async fn started() -> Self {
        let lab = Self::new();
        lab.runner.remove_leftovers().await;
        lab.worker.start();
        lab
    }

    fn next_build(&self, build: FakeBuild) {
        self.worker.builds.lock().unwrap().push(build);
    }

    fn request(&self, game_id: &str) -> BuildRequest {
        let rom = self.tmp.path().join("original.zip");
        std::fs::write(&rom, "rom").unwrap();
        BuildRequest {
            game_id: game_id.to_string(),
            console_id: ConsoleId::Switch,
            game_title: "Sample Game".to_string(),
            title_id: "0100000000010000".to_string(),
            repo_url: None,
            commit_hash: "abc1234".to_string(),
            version: "v1.0.0".to_string(),
            strategy: None,
            rom_path: Some(rom),
            keys_dir: None,
            firmware_path: None,
            work_dir: self.tmp.path().join("work"),
            opencode_home: self.tmp.path().join("opencode"),
            opencode_token: None,
            opencode_model: "opencode/big-pickle".to_string(),
            opencode_fallback_model: "auto".to_string(),
            ai_provider: Default::default(),
            ai_transport: Default::default(),
            target_os: TargetOs::Linux,
            cpu_cores: 1,
            simulate: false,
            cancel: Default::default(),
            full_log: Default::default(),
            metrics_tx: None,
        }
    }

    async fn build(&self, request: BuildRequest) -> (Result<BuildOutput, String>, Vec<BuildProgress>) {
        let (tx, mut rx) = mpsc::channel(256);
        let result = self.runner.run_build(request, tx).await;
        let mut steps = Vec::new();
        while let Some(step) = rx.recv().await {
            steps.push(step);
        }
        (result, steps)
    }

    fn received(&self) -> Vec<String> {
        self.worker.received.lock().unwrap().clone()
    }

    fn inputs(&self) -> usize {
        std::fs::read_dir(self.tmp.path().join("worker/input")).unwrap().count()
    }
}

fn mode(path: &Path) -> u32 {
    std::fs::metadata(path).unwrap().permissions().mode() & 0o777
}

#[tokio::test]
async fn a_job_uses_one_worker_and_leaves_everything_closed() {
    let lab = Lab::started().await;
    let (result, _) = lab.build(lab.request("a")).await;
    assert!(result.unwrap().staged_dir.unwrap().join("game").exists());
    assert_eq!((lab.runner.input_bytes("a"), lab.runner.input_bytes("b")), (3, 0));
    let mut req2 = lab.request("a");
    req2.opencode_fallback_model = "opencode-go/deepseek-v4-pro".to_string();
    lab.build(req2).await.0.unwrap();
    let build = lab.worker.last_build.lock().unwrap().clone().unwrap();
    assert!(!build.is_first, "the second platform keeps the files of the job");
    assert_eq!(build.opencode_fallback_model, "opencode-go/deepseek-v4-pro");
    let rom = build.rom_path.unwrap();
    assert!(rom.starts_with(lab.tmp.path().join("worker/input")));
    assert_eq!(std::fs::read(&rom).unwrap(), b"rom");
    assert_eq!(mode(&rom), 0o640);

    lab.runner.finish_job("a").await;
    assert_eq!(lab.received(), ["build a", "build a", "clean a"]);
    assert_eq!(lab.inputs(), 0);
    assert_eq!(lab.runner.input_bytes("a"), 0);
    assert_eq!(mode(&lab.layout.game_root("a")), 0o700);
    assert!(lab.layout.unclean_games().is_empty());
}

#[tokio::test]
async fn a_job_gets_a_copy_of_the_firmware_that_ends_with_it() {
    let lab = Lab::started().await;
    let firmware = lab.tmp.path().join("saved.zip");
    std::fs::write(&firmware, "firmware").unwrap();
    let mut request = lab.request("a");
    request.firmware_path = Some(firmware.clone());
    lab.build(request).await.0.unwrap();
    let build = lab.worker.last_build.lock().unwrap().clone().unwrap();
    let copy = build.firmware_path.unwrap();
    assert!(copy.starts_with(lab.tmp.path().join("worker/input")));
    assert_eq!(std::fs::read(&copy).unwrap(), b"firmware");
    assert_eq!(mode(&copy), 0o640);
    assert_eq!(lab.runner.input_bytes("a"), 3 + 8);

    lab.runner.finish_job("a").await;
    assert!(!copy.exists() && firmware.exists());
}

#[tokio::test]
async fn only_the_game_of_the_job_is_open() {
    let lab = Lab::started().await;
    for game in ["a", "b"] {
        lab.build(lab.request(game)).await.0.unwrap();
        lab.runner.finish_job(game).await;
    }
    assert_eq!(*lab.worker.open_games.lock().unwrap(), [["a"], ["b"]]);
}

#[tokio::test]
async fn the_door_is_closed_while_a_worker_has_a_job() {
    let lab = Lab::started().await;
    lab.build(lab.request("a")).await.0.unwrap();
    assert_eq!(mode(&lab.layout.control_dir()), 0o700);
    assert!(!lab.layout.socket_path().exists());
}

#[tokio::test]
async fn no_worker_can_connect_while_the_last_one_may_be_alive() {
    let lab = Lab::new();
    lab.layout.prepare().unwrap();
    // As a worker of a previous run of the server, which is still alive
    let lock = std::fs::File::open(lab.layout.lock_path()).unwrap();
    lock.lock().unwrap();
    lab.runner.remove_leftovers().await;
    tokio::time::sleep(Duration::from_millis(600)).await;
    assert_eq!(mode(&lab.layout.control_dir()), 0o700);
    assert_eq!(lab.runner.worker_online(), Some(false));

    drop(lock);
    lab.worker.start();
    lab.runner.wait_until_ready().await.unwrap();
    assert_eq!(lab.runner.worker_online(), Some(true));
}

#[tokio::test]
async fn a_dead_worker_fails_the_build_and_the_next_one_cleans() {
    let lab = Lab::started().await;
    lab.next_build(FakeBuild::Dies);
    let error = lab.build(lab.request("a")).await.0.unwrap_err();
    assert!(error.contains("worker stopped"), "{error}");
    lab.runner.finish_job("a").await;
    assert_eq!(lab.inputs(), 0);

    lab.build(lab.request("b")).await.0.unwrap();
    assert_eq!(lab.received(), ["build a", "clean a", "build b"]);
}

#[tokio::test]
async fn leftovers_that_cannot_be_deleted_are_tried_again_without_stopping_other_games() {
    let lab = Lab::started().await;
    *lab.worker.failing_cleans.lock().unwrap() = 2;
    lab.build(lab.request("a")).await.0.unwrap();
    lab.runner.finish_job("a").await;
    lab.runner.wait_until_ready().await.unwrap();
    assert_eq!(lab.received(), ["build a", "clean a", "clean a"]);
    assert_eq!(lab.layout.unclean_games(), ["a"]);
    assert_eq!(mode(&lab.layout.game_root("a")), 0o700);

    lab.build(lab.request("b")).await.0.unwrap();
    lab.runner.finish_job("b").await;
    lab.runner.wait_until_ready().await.unwrap();
    assert_eq!(lab.received()[3..], ["build b", "clean b", "clean a"]);
    assert!(lab.layout.unclean_games().is_empty());
}

#[tokio::test]
async fn without_a_worker_nothing_is_built() {
    let lab = Lab::new();
    lab.runner.remove_leftovers().await;
    tokio::time::pause();
    let error = lab.build(lab.request("a")).await.0.unwrap_err();
    assert!(error.contains("not available"), "{error}");
    assert!(!lab.tmp.path().join("work/a").exists());
}

#[tokio::test]
async fn a_disk_that_ignores_permissions_is_refused() {
    let mut lab = Lab::new();
    lab.worker.ignores_permissions = true;
    lab.runner.remove_leftovers().await;
    lab.worker.start();
    let error = lab.runner.wait_until_ready().await.unwrap_err();
    assert!(error.contains("closed folders"), "{error}");
}

#[tokio::test]
async fn a_server_that_cannot_set_owners_is_refused() {
    // SAFETY: geteuid has no arguments and cannot fail
    let user = unsafe { libc::geteuid() };
    if user == 0 {
        return; // root can
    }
    let tmp = TempDir::new().unwrap();
    let error = WorkerLayout::new(&tmp.path().join("worker")).prepare().unwrap_err();
    assert!(error.contains("must run as root"), "{error}");
}

#[tokio::test]
async fn cancelling_stops_the_build() {
    for build in [FakeBuild::Hangs, FakeBuild::IgnoresStop] {
        let lab = Lab::started().await;
        lab.next_build(build);
        let request = lab.request("a");
        let cancel = request.cancel.clone();
        let received = lab.worker.received.clone();
        tokio::spawn(async move {
            while received.lock().unwrap().is_empty() {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            cancel.cancel();
        });
        let (result, _) = lab.build(request).await;
        assert_eq!(result.unwrap_err(), BUILD_CANCELLED);
        lab.runner.finish_job("a").await;
        assert_eq!(lab.inputs(), 0);
        assert!(lab.received().contains(&"stop".to_string()));
        // And the runner still works
        lab.build(lab.request("b")).await.0.unwrap();
    }
}

#[tokio::test]
async fn what_the_worker_says_is_not_trusted() {
    let lab = Lab::started().await;
    let step = BuildProgress {
        progress: 255,
        phase_index: 200,
        label: "secret-token\u{1b}[31m".repeat(50),
        indeterminate: false,
        log: Some(JobLog { level: "<b>".into(), ..JobLog::now("info", "has secret-token") }),
    };
    lab.next_build(FakeBuild::Sends(vec![
        WorkerMessage::Event(WorkerEvent::Step(step)),
        WorkerMessage::Event(WorkerEvent::Output(format!("{}secret-token", "x".repeat(390)))),
        WorkerMessage::Ended { error: Some(format!("secret-token {}", "y".repeat(9000))) },
    ]));
    let mut request = lab.request("a");
    let logs = lab.tmp.path().join("logs");
    let redactor = SecretRedactor::new([Some("secret-token")]);
    request.full_log = std::sync::Arc::new(BuildLog::create(&logs, redactor, 1024 * 1024));
    let (result, steps) = lab.build(request).await;

    let error = result.unwrap_err();
    assert!(error.starts_with("[REDACTED]") && error.chars().count() <= 2000);
    for step in &steps {
        assert!(step.progress <= 95 && step.phase_index <= 4 && step.label.chars().count() <= 100);
        assert!(!step.label.contains('\u{1b}'));
        let text = format!("{:?}", step);
        // Neither the token nor the half that a cut would leave
        assert!(!text.contains("secret"), "{text}");
    }
    assert!(steps.iter().filter_map(|s| s.log.as_ref()).all(|log| log.level != "<b>"));
}

#[tokio::test]
async fn an_output_folder_replaced_by_a_link_is_refused() {
    let lab = Lab::started().await;
    let outside = lab.tmp.path().join("outside");
    std::fs::create_dir(&outside).unwrap();
    std::fs::write(outside.join("private"), "x").unwrap();
    lab.build(lab.request("a")).await.0.unwrap();
    let build = lab.worker.last_build.lock().unwrap().clone().unwrap();
    std::fs::remove_dir_all(lab.worker.staged_dir(&build)).unwrap();
    symlink(&outside, lab.worker.staged_dir(&build)).unwrap();
    lab.next_build(FakeBuild::Sends(vec![]));
    let fake = lab.worker.clone();
    // `Sends` writes through the link, as a build could do
    fake.builds.lock().unwrap()[0] = FakeBuild::Sends(vec![WorkerMessage::Ended { error: None }]);
    assert!(lab.build(lab.request("a")).await.0.is_err());
}

#[tokio::test]
async fn a_huge_output_is_refused() {
    let lab = Lab::started().await;
    lab.build(lab.request("a")).await.0.unwrap();
    let build = lab.worker.last_build.lock().unwrap().clone().unwrap();
    // Takes no space on the disk
    let file = std::fs::File::create(lab.worker.staged_dir(&build).join("huge")).unwrap();
    file.set_len(200 * 1024 * 1024 * 1024).unwrap();
    let error = lab.build(lab.request("a")).await.0.unwrap_err();
    assert!(error.contains("too big"), "{error}");
}

#[tokio::test]
async fn deleting_a_game_removes_its_folder() {
    let lab = Lab::started().await;
    lab.build(lab.request("a")).await.0.unwrap();
    lab.runner.finish_job("a").await;
    lab.runner.remove_game("a").await;
    assert!(!lab.layout.game_root("a").exists());
    lab.runner.remove_game("../..").await;
    assert!(lab.layout.lock_path().exists());
}

#[test]
fn the_worker_is_never_replaced_by_a_runner_without_isolation() {
    let tmp = TempDir::new().unwrap();
    let dir = tmp.path().join("missing");
    for (mode, dir) in [("auto", Some(dir.as_path())), ("worker", Some(&dir)), ("worker", None)] {
        let runner = create_build_runner(mode, tmp.path(), dir);
        assert_eq!(runner.mode_name(), "worker", "{mode} {dir:?}");
        assert!(runner.isolates_builds());
        assert_eq!(runner.max_parallel_builds(), Some(1));
    }
    let local = create_build_runner("local", tmp.path(), Some(&dir));
    assert_eq!((local.mode_name(), local.isolates_builds()), ("local", false));
    assert_eq!(local.worker_online(), None);
}

#[tokio::test]
async fn startup_cleans_legacy_repo_without_following_symlinks() {
    let lab = Lab::new();
    let legacy = lab.layout.game_root("a").join("a/repo");
    std::fs::create_dir_all(&legacy).unwrap();
    let clean_game = lab.layout.game_root("b").join("b");
    std::fs::create_dir_all(&clean_game).unwrap();
    let outside = lab.tmp.path().join("outside-game");
    std::fs::create_dir_all(outside.join("repo")).unwrap();
    std::fs::create_dir_all(lab.layout.game_root("c")).unwrap();
    symlink(&outside, lab.layout.game_root("c").join("c")).unwrap();

    lab.runner.remove_leftovers().await;
    lab.worker.start();
    lab.runner.wait_until_ready().await.unwrap();

    assert_eq!(lab.received(), ["clean a"]);
    assert!(lab.layout.unclean_games().is_empty());
}
