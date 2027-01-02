use std::path::{Path, PathBuf};

use chrono::{Duration, Utc};
use uuid::Uuid;

use crate::data::model::app_settings::AppSettings;
use crate::data::model::blackout_window::BlackoutWindow;
use crate::data::model::build_artifact::BuildArtifact;
use crate::data::model::build_strategy::BuildStrategy;
use crate::data::model::cloud_config::CloudConfig;
use crate::data::model::console_id::ConsoleId;
use crate::data::model::game::Game;
use crate::data::model::game_repo_info::GameRepoInfo;
use crate::data::model::game_status::GameStatus;
use crate::data::model::job_log::JobLog;
use crate::data::model::target_os::TargetOs;
use crate::data::model::target_os_flags::TargetOsFlags;
use crate::data::model::user::User;
use crate::data::model::user_role::UserRole;
use crate::di::app_state::AppState;
use crate::engine::builder::portable_packager::package_portable_zip;
use crate::util::app_logger;
use crate::util::crypto::hash_password;
use crate::util::file_progress::FileProgress;

const MIN_DEMO_PASSWORD_LEN: usize = 6;

fn locate_design_covers_dir() -> Option<PathBuf> {
    // Check env override and relative paths (both NFC and NFD Unicode forms)
    let candidates = [
        std::env::var("RECOMPILERR_SEED_COVERS_DIR").ok().map(PathBuf::from),
        Some(PathBuf::from("../Disen\u{0303}o-UI_UX-Recompilerr/assets/covers")),
        Some(PathBuf::from("../Dise\u{00f1}o-UI_UX-Recompilerr/assets/covers")),
    ];

    candidates
        .into_iter()
        .flatten()
        .find(|p| p.exists() && p.is_dir())
}

fn copy_cover_if_available(
    covers_src: Option<&Path>,
    covers_dst: &Path,
    game_id: &str,
    file_name: Option<&str>,
) -> Option<String> {
    let fname = file_name?;
    let src_dir = covers_src?;
    let src = src_dir.join(fname);
    if !src.exists() {
        return None;
    }
    let dst = covers_dst.join(format!("{}.jpg", game_id));
    if std::fs::copy(&src, &dst).is_ok() {
        Some(dst.to_string_lossy().to_string())
    } else {
        None
    }
}

pub async fn maybe_seed_demo_data(state: &AppState) -> Result<(), String> {
    let existing_users = state
        .user_repo
        .count()
        .await
        .map_err(|e| format!("demo seed user count failed: {}", e))?;

    if existing_users > 0 {
        app_logger::info(
            "maybe_seed_demo_data",
            "database already initialized; skipping demo seed",
        );
        return Ok(());
    }

    // Demo accounts include an administrator, so their password must never be a published default.
    let demo_password = state
        .config
        .demo_password
        .as_deref()
        .filter(|p| p.len() >= MIN_DEMO_PASSWORD_LEN)
        .ok_or_else(|| {
            format!(
                "RECOMPILERR_DEMO_SEED requires RECOMPILERR_DEMO_PASSWORD (at least {} characters)",
                MIN_DEMO_PASSWORD_LEN
            )
        })?;

    app_logger::info(
        "maybe_seed_demo_data",
        "seeding demo users, settings, console keys, and 10 Nintendo Switch games",
    );

    let now = Utc::now();
    let seed_users = [
        (
            "u-admin",
            "admin",
            "Carlos Méndez",
            UserRole::Admin,
            true,
            Some((now - Duration::hours(1)).to_rfc3339()),
        ),
        (
            "u-elena",
            "elena",
            "Elena Ruiz",
            UserRole::User,
            true,
            Some((now - Duration::hours(14)).to_rfc3339()),
        ),
        (
            "u-marcos",
            "marcos",
            "Marcos Vega",
            UserRole::User,
            true,
            Some((now - Duration::days(3)).to_rfc3339()),
        ),
        (
            "u-guest",
            "salon",
            "Living Room PC",
            UserRole::User,
            false,
            Some((now - Duration::days(14)).to_rfc3339()),
        ),
    ];

    for (id, username, display_name, role, active, last_login_at) in seed_users {
        let user = User {
            id: id.to_string(),
            username: username.to_string(),
            display_name: display_name.to_string(),
            initials: User::compute_initials(display_name, username),
            role,
            active,
            password_hash: hash_password(demo_password)?,
            last_login_at,
            created_at: (now - Duration::days(30)).to_rfc3339(),
            ai_configured: false,
        };
        state
            .user_repo
            .create(&user)
            .await
            .map_err(|e| format!("failed to seed user {}: {}", username, e))?;
    }

    // Seed default settings
    let cpu_total = state.scheduler.available_cpus();
    let mut settings = AppSettings {
        opencode_connected: true,
        opencode_model: state.config.opencode_model.clone(),
        opencode_fallback_model: state.config.opencode_fallback_model.clone(),
        opencode_token_masked: None,
        opencode_token_set: true,
        ai: Default::default(),
        ai_config_mode: Default::default(),
        github_token_masked: None,
        github_token_set: true,
        cpu_assigned: 4.min(cpu_total).max(1),
        concurrency: 1,
        check_frequency: "weekly".to_string(),
        auto_recompile: false,
        retention: "last2".to_string(),
        build_cache_mode: Default::default(),
        quiet_enabled: false,
        quiet_rules: vec![
            BlackoutWindow {
                id: "r1".to_string(),
                start: "09:00".to_string(),
                end: "23:00".to_string(),
                days: vec!["L", "M", "X", "J", "V"]
                    .into_iter()
                    .map(String::from)
                    .collect(),
            },
            BlackoutWindow {
                id: "r2".to_string(),
                start: "11:00".to_string(),
                end: "16:00".to_string(),
                days: vec!["S", "D"].into_iter().map(String::from).collect(),
            },
        ],
        target_os: TargetOsFlags {
            windows: true,
            linux: false,
            steamdeck: false,
            macos: false,
        },
        cloud: CloudConfig::default(),
        api_auth_required: true,
        api_unauthenticated_admin_user_id: None,
        api_unauthenticated_admin_username: None,
        api_auth_forced_by_env: false,
        opencode_token_raw: Some("oc_live_89f4c21a77e3d0b9a1f24e6c90".to_string()),
        github_token_raw: Some("ghp_recompilerr_94K2mPqX81aZ".to_string()),
    };
    settings.refresh_masked_tokens();
    state
        .settings_repo
        .save_settings(&settings)
        .await
        .map_err(|e| format!("failed to seed settings: {}", e))?;

    state
        .settings_repo
        .save_console_aux(
            ConsoleId::Switch,
            "configured",
            "prod.keys · title.keys (v19.0.1)",
        )
        .await
        .map_err(|e| format!("failed to seed console aux: {}", e))?;

    let covers_src = locate_design_covers_dir();
    let covers_dst = state.config.covers_dir();

    struct SeedBuildSpec {
        version: &'static str,
        commit: &'static str,
        days_ago: i64,
        is_current: bool,
    }

    struct SeedGameSpec {
        id: &'static str,
        title: &'static str,
        initials: &'static str,
        title_id: &'static str,
        cover_file: Option<&'static str>,
        status: GameStatus,
        progress: u8,
        progress_label: Option<&'static str>,
        phase_index: u8,
        queue_position: Option<u32>,
        days_ago: i64,
        repo: Option<(&'static str, &'static str, &'static str, &'static str)>,
        update_summary: Option<&'static str>,
        error_diagnosis: Option<&'static str>,
        improvements: Vec<&'static str>,
        strategy: Option<(&'static str, &'static str, &'static str)>,
        builds: Vec<SeedBuildSpec>,
        logs: Vec<(&'static str, &'static str, &'static str)>,
    }

    let specs = vec![
        SeedGameSpec {
            id: "zelda-botw",
            title: "The Legend of Zelda: Breath of the Wild",
            initials: "ZB",
            title_id: "01007EF00011E000",
            cover_file: Some("zelda-botw.jpg"),
            status: GameStatus::Ready,
            progress: 100,
            progress_label: None,
            phase_index: 5,
            queue_position: None,
            days_ago: 2,
            repo: Some((
                "nx-static/botw-recomp",
                "https://github.com/nx-static/botw-recomp",
                "a84c91f",
                "v0.9.4",
            )),
            update_summary: None,
            error_diagnosis: None,
            improvements: vec![
                "Fixed audio stutter during cutscenes and shrine transitions.",
                "Stable 60 FPS in Kakariko and Korok Forest via AOT shader cache.",
                "Automatic Xbox, DualSense and Switch Pro controller mapping out of the box.",
            ],
            strategy: Some((
                "Clang 19, Ninja, SDL3, Vulkan SDK 1.4, zstd",
                "cmake -B build -G Ninja -DNX_STATIC_TARGET=win64 && ninja -C build botw_portable",
                "Auto-packaged BotW-Portable-Win64.zip with static runtime and direct .exe launcher.",
            )),
            builds: vec![
                SeedBuildSpec { version: "v0.9.4", commit: "a84c91f", days_ago: 2, is_current: true },
                SeedBuildSpec { version: "v0.9.1", commit: "62de104", days_ago: 17, is_current: false },
            ],
            logs: vec![
                ("info", "02:14:02", "[OpenCode] Verified commit a84c91f on nx-static/botw-recomp (signed release)."),
                ("info", "02:14:15", "[Analyzer] Detected CMake + Ninja pipeline; cross-target x86_64-w64-mingw32 ready."),
                ("info", "02:18:44", "[Recomp] Lifting 48,210 AArch64 functions -> C++20 IR (4 CPU threads)..."),
                ("info", "02:27:19", "[Linker] Linked static Vulkan runtime + SDL3 audio backend (0 warnings)."),
                ("ok", "02:29:04", "[Packager] Created BotW-Portable-Win64-a84c91f.zip. SHA-256 verified."),
            ],
        },
        SeedGameSpec {
            id: "mario-odyssey",
            title: "Super Mario Odyssey",
            initials: "MO",
            title_id: "0100000000010000",
            cover_file: Some("mario-odyssey.jpg"),
            status: GameStatus::Recompiling,
            progress: 64,
            progress_label: Some("Compiling · 64%"),
            phase_index: 3,
            queue_position: None,
            days_ago: 0,
            repo: Some((
                "nx-static/odyssey-recomp",
                "https://github.com/nx-static/odyssey-recomp",
                "f31b8e2",
                "v0.8.2",
            )),
            update_summary: None,
            error_diagnosis: None,
            improvements: vec![
                "Native 21:9 ultrawide support with centered HUD.",
                "35% faster initial loading in Metro Kingdom.",
            ],
            strategy: Some((
                "LLVM 19, CMake 3.30, DXC, SDL3",
                "python3 scripts/recomp_build.py --preset win-portable --jobs 4",
                "Generates SuperMarioOdyssey.exe with embedded data/ folders inside portable .zip.",
            )),
            builds: vec![SeedBuildSpec {
                version: "v0.8.0",
                commit: "91cd02a",
                days_ago: 10,
                is_current: true,
            }],
            logs: vec![
                ("info", "11:02:11", "[Scheduler] Allocated 4 CPU cores (slot 1/1)."),
                ("info", "11:03:05", "[OpenCode] Extracted main.nso & subsdk1 from uploaded dump."),
                ("info", "11:08:40", "[Recomp] Translating symbol table [19,420 / 30,310 functions] (64%)."),
                ("info", "11:19:52", "[Clang] Compiling object batch 142/220 (project build flags)..."),
            ],
        },
        SeedGameSpec {
            id: "xenoblade-de",
            title: "Xenoblade Chronicles: Definitive Edition",
            initials: "XC",
            title_id: "0100FF500E34A000",
            cover_file: Some("xenoblade-de.jpg"),
            status: GameStatus::UpdateAvailable,
            progress: 100,
            progress_label: None,
            phase_index: 5,
            queue_position: None,
            days_ago: 1,
            repo: Some((
                "nx-static/xcde-recomp",
                "https://github.com/nx-static/xcde-recomp",
                "c70a441",
                "v0.6.1 → v0.7.0",
            )),
            update_summary: Some(
                "OpenCode verified v0.7.0: fixed volumetric shadows on Bionis Leg, memory leak fix in long battles, and +22% FPS on integrated GPUs.",
            ),
            error_diagnosis: None,
            improvements: vec![
                "Unlocked internal resolution up to 4K without UI artifacts.",
                "Fixed lip-sync timing on both Japanese and English audio tracks.",
            ],
            strategy: Some((
                "Rust 1.84, Clang 19, Vulkan-Headers",
                "cargo xtask build-win64 --release --portable-zip",
                "Self-contained portable ZIP with XCDE.exe and precompiled shader profile.",
            )),
            builds: vec![SeedBuildSpec {
                version: "v0.6.1",
                commit: "40ae118",
                days_ago: 12,
                is_current: true,
            }],
            logs: vec![
                ("info", "04:00:12", "[OpenCode] Upstream tag v0.7.0 detected (142 commits ahead of installed v0.6.1)."),
                ("warn", "04:00:19", "[Policy] Auto-recompile disabled — marked as update_available for admin review."),
            ],
        },
        SeedGameSpec {
            id: "smash-ultimate",
            title: "Super Smash Bros. Ultimate",
            initials: "SS",
            title_id: "01006A800016E000",
            cover_file: Some("smash-ultimate.jpg"),
            status: GameStatus::Failed,
            progress: 78,
            progress_label: Some("Link stage error"),
            phase_index: 3,
            queue_position: None,
            days_ago: 1,
            repo: Some((
                "nx-static/ssbu-recomp",
                "https://github.com/nx-static/ssbu-recomp",
                "e09d312",
                "v0.5.3",
            )),
            update_summary: None,
            error_diagnosis: Some(
                "The latest repository revision requires update 13.0.3 keys to unpack a DLC stage module, which is missing from the current dump. Your previous stable build (v0.5.1) remains intact and ready to download.",
            ),
            improvements: vec![
                "Input latency reduced by 1.5 frames with 1000 Hz USB polling.",
                "Stable 4-player local multiplayer controller assignment.",
            ],
            strategy: Some((
                "Clang 19, LLD, Python 3.12, hactoolnet",
                "make -j4 TARGET=windows-x64 PORTABLE=1",
                "SmashUltimate-Win64.zip with standalone binary and arc directories.",
            )),
            builds: vec![SeedBuildSpec {
                version: "v0.5.1",
                commit: "81bc09f",
                days_ago: 19,
                is_current: true,
            }],
            logs: vec![
                ("info", "23:05:10", "[OpenCode] Cloning nx-static/ssbu-recomp @ e09d312..."),
                ("info", "23:11:42", "[Recomp] Lifting core fighter engine (78% complete)."),
                ("error", "23:14:09", "[ERROR] Missing NCA section key for DLC stage pack 01006A800016F00A (expected rev 13.0.3)."),
                ("error", "23:14:10", "[Build] Process exited with code 2. Preserving previous artifact v0.5.1."),
            ],
        },
        SeedGameSpec {
            id: "mario-kart-8",
            title: "Mario Kart 8 Deluxe",
            initials: "MK",
            title_id: "0100152000022000",
            cover_file: Some("mario-kart-8.jpg"),
            status: GameStatus::Ready,
            progress: 100,
            progress_label: None,
            phase_index: 5,
            queue_position: None,
            days_ago: 3,
            repo: Some((
                "nx-static/mk8dx-recomp",
                "https://github.com/nx-static/mk8dx-recomp",
                "3f120ab",
                "v1.1.0",
            )),
            update_summary: None,
            error_diagnosis: None,
            improvements: vec![
                "Locked 60 FPS 4-player split-screen at 1440p.",
                "Async Vulkan pipeline compilation with zero first-lap stutter.",
            ],
            strategy: Some((
                "MSVC/Clang-cl, Ninja, SDL3, Vulkan",
                "cmake --workflow --preset win-portable-release",
                "MK8DX-Portable-Win64.zip ready for one-click MarioKart8DX.exe launch.",
            )),
            builds: vec![
                SeedBuildSpec { version: "v1.1.0", commit: "3f120ab", days_ago: 3, is_current: true },
                SeedBuildSpec { version: "v1.0.4", commit: "19ab77c", days_ago: 22, is_current: false },
            ],
            logs: vec![
                ("info", "03:11:02", "[OpenCode] Build verification succeeded for v1.1.0."),
                ("ok", "03:24:18", "[Packager] Artifact MK8DX-Portable-Win64.zip published."),
            ],
        },
        SeedGameSpec {
            id: "luigis-mansion-3",
            title: "Luigi's Mansion 3",
            initials: "LM",
            title_id: "0100DCA0064A6000",
            cover_file: Some("luigis-mansion-3.jpg"),
            status: GameStatus::Preparing,
            progress: 35,
            progress_label: Some("Analyzing repo..."),
            phase_index: 2,
            queue_position: None,
            days_ago: 0,
            repo: Some((
                "nx-static/lm3-recomp",
                "https://github.com/nx-static/lm3-recomp",
                "5d22019",
                "v0.3.0-beta",
            )),
            update_summary: None,
            error_diagnosis: None,
            improvements: vec![
                "OpenCode is inspecting CMakeLists.txt and verifying required DSP audio SDK dependencies.",
            ],
            strategy: Some((
                "Detecting toolchain (Clang 19 + Meson)...",
                "Evaluating optimal portable build recipe...",
                "Pending output artifact verification.",
            )),
            builds: vec![],
            logs: vec![
                ("info", "11:16:04", "[OpenCode] Repository nx-static/lm3-recomp matched TitleID 0100DCA0064A6000."),
                ("info", "11:18:19", "[Analyzer] Resolving custom Meson subprojects and shader converter flags..."),
            ],
        },
        SeedGameSpec {
            id: "fire-emblem-3h",
            title: "Fire Emblem: Three Houses",
            initials: "FE",
            title_id: "010055D009F78000",
            cover_file: Some("fire-emblem-3h.jpg"),
            status: GameStatus::Searching,
            progress: 22,
            progress_label: Some("Searching projects..."),
            phase_index: 1,
            queue_position: None,
            days_ago: 0,
            repo: None,
            update_summary: None,
            error_diagnosis: None,
            improvements: vec![
                "Searching public static recompilation repositories matching the NSO binary hash.",
            ],
            strategy: None,
            builds: vec![],
            logs: vec![
                ("info", "11:20:01", "[OpenCode] Computing NSO Build-ID hash for 010055D009F78000..."),
                ("info", "11:20:08", "[GitHub] Querying static recompilation indexes & release tags..."),
            ],
        },
        SeedGameSpec {
            id: "links-awakening",
            title: "The Legend of Zelda: Link's Awakening",
            initials: "LA",
            title_id: "01006BB00C6F0000",
            cover_file: Some("links-awakening.jpg"),
            status: GameStatus::Queued,
            progress: 0,
            progress_label: Some("Queued (#1)"),
            phase_index: 2,
            queue_position: Some(1),
            days_ago: 1,
            repo: Some((
                "nx-static/las-recomp",
                "https://github.com/nx-static/las-recomp",
                "77c10fe",
                "v0.7.5",
            )),
            update_summary: None,
            error_diagnosis: None,
            improvements: vec![
                "Optional tilt-shift removal and zero frame drops across map transitions.",
                "16:10 and 21:9 aspect ratio support.",
            ],
            strategy: Some((
                "Clang 19, CMake, SDL3",
                "cmake --build build-win --target package_portable",
                "LinksAwakening-Win64.zip portable archive.",
            )),
            builds: vec![SeedBuildSpec {
                version: "v0.7.2",
                commit: "22ae904",
                days_ago: 16,
                is_current: true,
            }],
            logs: vec![(
                "info",
                "09:00:00",
                "[Scheduler] Job #1 queued. Ready for next available build window.",
            )],
        },
        SeedGameSpec {
            id: "mario-3d-world",
            title: "Super Mario 3D World + Bowser's Fury",
            initials: "3W",
            title_id: "010028600EBDA000",
            cover_file: Some("mario-3d-world.jpg"),
            status: GameStatus::Uncompiled,
            progress: 0,
            progress_label: None,
            phase_index: 0,
            queue_position: None,
            days_ago: 4,
            repo: None,
            update_summary: None,
            error_diagnosis: None,
            improvements: vec![
                "The .zip archive passed integrity checks. Start an OpenCode search to compile your first portable build.",
            ],
            strategy: None,
            builds: vec![],
            logs: vec![(
                "ok",
                "18:42:10",
                "[Ingest] Verified dump SuperMario3DWorld_BF.zip (SHA-256 OK).",
            )],
        },
        SeedGameSpec {
            id: "astral-chain",
            title: "Astral Chain",
            initials: "AC",
            title_id: "01007300020FA000",
            cover_file: None,
            status: GameStatus::NoProjectFound,
            progress: 0,
            progress_label: None,
            phase_index: 1,
            queue_position: None,
            days_ago: 6,
            repo: None,
            update_summary: None,
            error_diagnosis: None,
            improvements: vec![
                "OpenCode has not found a compatible public static recompilation project yet. The server checks automatically every week.",
            ],
            strategy: None,
            builds: vec![],
            logs: vec![
                ("info", "03:00:05", "[OpenCode] Weekly scan completed for TitleID 01007300020FA000: 0 compatible repositories found."),
                ("info", "03:00:06", "[Scheduler] Next automatic discovery scheduled in 7 days."),
            ],
        },
    ];

    for spec in specs {
        let cover_path = copy_cover_if_available(
            covers_src.as_deref(),
            &covers_dst,
            spec.id,
            spec.cover_file,
        );
        let cover_url = cover_path
            .as_ref()
            .map(|_| format!("/api/v1/games/{}/cover", spec.id));
        let updated_at = (now - Duration::days(spec.days_ago)).to_rfc3339();
        let created_at = (now - Duration::days(spec.days_ago + 10)).to_rfc3339();

        let has_build = !spec.builds.is_empty();
        let mut latest_build_size = 0u64;
        let mut latest_build_at = None;
        let mut generated_artifacts = Vec::new();

        for b in &spec.builds {
            let pkg = package_portable_zip(
                spec.id,
                spec.title,
                spec.title_id,
                b.version,
                b.commit,
                TargetOs::Windows,
                None,
                &state.config.builds_dir,
                true,
                None,
                &FileProgress::default(),
            )?;
            let art_created = (now - Duration::days(b.days_ago)).to_rfc3339();
            if b.is_current {
                latest_build_size = pkg.size_bytes;
                latest_build_at = Some(art_created.clone());
            }
            generated_artifacts.push(BuildArtifact {
                id: format!("art-{}", Uuid::new_v4().simple()),
                game_id: spec.id.to_string(),
                version: b.version.to_string(),
                commit_hash: b.commit.to_string(),
                target_os: TargetOs::Windows,
                gpu_vendor: None,
                file_name: pkg.file_name,
                file_path: pkg.file_path.to_string_lossy().to_string(),
                size_bytes: pkg.size_bytes,
                sha256: pkg.sha256,
                is_current: b.is_current,
                created_at: art_created,
                encrypted: false,
                repo_name: spec.repo.map(|(name, _, _, _)| name.to_string()),
                repo_url: spec.repo.map(|(_, url, _, _)| url.to_string()),
            });
        }

        let game = Game {
            id: spec.id.to_string(),
            console_id: ConsoleId::Switch,
            title: spec.title.to_string(),
            initials: spec.initials.to_string(),
            title_id: spec.title_id.to_string(),
            cover_url,
            cover_path,
            rom_path: None,
            rom_file_name: Some(format!("{}_Dump.zip", spec.id)),
            rom_size_bytes: 2_400_000_000,
            rom_encrypted: false,
            status: spec.status,
            progress: spec.progress,
            progress_label: spec.progress_label.map(String::from),
            phase_index: spec.phase_index,
            queue_position: spec.queue_position,
            stalled_since: None,
            build_activity: None,
            has_build,
            latest_build_size_bytes: latest_build_size,
            latest_build_at,
            os_ready: if has_build {
                TargetOsFlags {
                    windows: true,
                    linux: false,
                    steamdeck: false,
                    macos: false,
                }
            } else {
                TargetOsFlags::empty()
            },
            repo: spec.repo.map(|(name, url, commit, version)| GameRepoInfo {
                name: name.to_string(),
                url: url.to_string(),
                commit_hash: commit.to_string(),
                version: version.to_string(),
                last_check_at: Some((now - Duration::hours(6)).to_rfc3339()),
                next_check_at: Some((now + Duration::days(7)).to_rfc3339()),
            }),
            platform_repos: Vec::new(),
            last_search_at: None,
            update_summary: spec.update_summary.map(String::from),
            error_diagnosis: spec.error_diagnosis.map(String::from),
            improvements: spec.improvements.into_iter().map(String::from).collect(),
            strategy: spec.strategy.map(|(deps, cmd, pkg)| BuildStrategy {
                deps: deps.to_string(),
                command: cmd.to_string(),
                packaging: pkg.to_string(),
            }),
            candidates: Vec::new(),
            builds: Vec::new(),
            pending_uploads: Vec::new(),
            deleted_builds: Vec::new(),
            logs: spec
                .logs
                .into_iter()
                .map(|(lvl, ts, msg)| JobLog {
                    level: lvl.to_string(),
                    ts: ts.to_string(),
                    msg: msg.to_string(),
                    detail: false,
                })
                .collect(),
            created_at,
            updated_at,
        };

        state
            .game_repo
            .upsert(&game)
            .await
            .map_err(|e| format!("failed to seed game {}: {}", spec.id, e))?;

        for art in &generated_artifacts {
            state
                .artifact_repo
                .insert_raw(art)
                .await
                .map_err(|e| format!("failed to seed artifact for {}: {}", spec.id, e))?;
        }
    }

    app_logger::info("maybe_seed_demo_data", "demo seed completed successfully");
    Ok(())
}
