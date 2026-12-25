use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use chrono::Utc;
use reqwest::Client;
use serde::Deserialize;
use tokio::process::Command;
use tokio::sync::mpsc;

use crate::data::model::ai_provider_id::AiProviderId;
use crate::data::model::ai_transport_mode::AiTransportMode;
use crate::data::model::build_strategy::BuildStrategy;
use crate::data::model::console_id::ConsoleId;
use crate::data::model::game::{normalize_repo_identity, Game};
use crate::data::model::game_repo_info::GameRepoInfo;
use crate::data::model::job_log::JobLog;
use crate::data::model::opencode_local_stats::OpenCodeLocalStats;
use crate::data::model::opencode_quota_window::OpenCodeQuotaWindow;
use crate::data::model::opencode_usage_response::OpenCodeUsageResponse;
use crate::data::model::platform_repo_assignment::PlatformRepoAssignment;
use crate::data::model::platform_repo_status::PlatformRepoStatus;
use crate::data::model::target_os::TargetOs;
use crate::engine::ai::ai_provider::{
    AiConnectionTest, AiProvider, DiagnosisResult, DiscoveryResult,
};
use crate::engine::ai::ai_provider_registry::AiProviderRegistry;
use crate::engine::ai::ai_runtime_config::AiRuntimeConfig;
use crate::engine::ai::opencode_fallback::{
    classify_fallback_reason, format_fallback_log, resolve_fallback_model, FALLBACK_AUTO,
    FALLBACK_NONE,
};
use crate::engine::ai::upstream_enrichment::build_simulated_upstream_metadata;
use crate::util::app_logger;

const AWESOME_SWITCH_RECOMP_URL: &str =
    "https://raw.githubusercontent.com/AIshihzong/awesome-switch-recomp/main/README.md";
const OPENCODE_GO_USAGE_URLS: [&str; 2] = [
    "https://opencode.ai/inference/go/v1/usage",
    "https://opencode.ai/zen/go/v1/usage",
];

pub struct OpenCodeProvider {
    http: Client,
    opencode_home: PathBuf,
    default_model: String,
    simulate_mode: bool,
    opencode_bin: String,
}

impl OpenCodeProvider {
    pub fn new() -> Self {
        Self::with_config(
            std::env::temp_dir().join("recompilerr-opencode"),
            "opencode/big-pickle".to_string(),
            false,
        )
    }

    pub fn with_config(
        opencode_home: PathBuf,
        default_model: String,
        simulate_mode: bool,
    ) -> Self {
        let http = Client::builder()
            .timeout(Duration::from_secs(15))
            .user_agent("Recompilerr/1.0 (+https://github.com/recompilerr)")
            .build()
            .unwrap_or_else(|_| Client::new());
        Self {
            http,
            opencode_home,
            default_model,
            simulate_mode,
            opencode_bin: "opencode".to_string(),
        }
    }

    pub fn with_binary(mut self, bin: impl Into<String>) -> Self {
        self.opencode_bin = bin.into();
        self
    }

    pub async fn detect_opencode_cli() -> bool {
        Self::detect_opencode_cli_at("opencode").await
    }

    pub async fn detect_opencode_cli_at(bin: &str) -> bool {
        match tokio::time::timeout(
            Duration::from_secs(3),
            Command::new(bin).arg("--version").output(),
        )
        .await
        {
            Ok(Ok(out)) => out.status.success(),
            _ => false,
        }
    }

    fn apply_opencode_env(cmd: &mut Command, opencode_home: &Path, token: &str) {
        let data = opencode_home.join("data");
        let config = opencode_home.join("config");
        let cache = opencode_home.join("cache");
        let state = opencode_home.join("state");
        let _ = std::fs::create_dir_all(&data);
        let _ = std::fs::create_dir_all(&config);
        let _ = std::fs::create_dir_all(&cache);
        let _ = std::fs::create_dir_all(&state);

        cmd.env("OPENCODE_API_KEY", token)
            .env("OPENCODE_GO_API_KEY", token)
            .env("XDG_DATA_HOME", data)
            .env("XDG_CONFIG_HOME", config)
            .env("XDG_CACHE_HOME", cache)
            .env("XDG_STATE_HOME", state);
    }

    fn resolve_model(&self, model_override: Option<&str>) -> String {
        model_override
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(String::from)
            .unwrap_or_else(|| self.default_model.clone())
    }

    async fn run_opencode_text(
        &self,
        prompt: &str,
        token: &str,
        model_override: Option<&str>,
        fallback_setting: Option<&str>,
        timeout_secs: u64,
        logs: &mut Vec<JobLog>,
    ) -> Result<String, String> {
        self.run_opencode_text_in(
            &self.opencode_home,
            prompt,
            token,
            model_override,
            fallback_setting,
            timeout_secs,
            logs,
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    async fn run_opencode_text_in(
        &self,
        opencode_home: &Path,
        prompt: &str,
        token: &str,
        model_override: Option<&str>,
        fallback_setting: Option<&str>,
        timeout_secs: u64,
        logs: &mut Vec<JobLog>,
    ) -> Result<String, String> {
        let token = token.trim();
        if token.is_empty() {
            return Err("OpenCode API token is empty".to_string());
        }
        if !Self::detect_opencode_cli_at(&self.opencode_bin).await {
            return Err("`opencode` CLI binary not found in PATH".to_string());
        }

        let primary = self.resolve_model(model_override);
        let fallback = fallback_setting.and_then(|s| resolve_fallback_model(&primary, s));
        let mut models_to_try = vec![primary.clone()];
        if let Some(fb) = fallback {
            models_to_try.push(fb);
        }

        let mut last_err = String::from("OpenCode execution failed");
        for (idx, model) in models_to_try.iter().enumerate() {
            let mut cmd = Command::new(&self.opencode_bin);
            cmd.args(["run", "--standalone", "--auto", "--model", model, prompt]);
            cmd.kill_on_drop(true);
            Self::apply_opencode_env(&mut cmd, opencode_home, token);

            let err_detail =
                match tokio::time::timeout(Duration::from_secs(timeout_secs), cmd.output()).await {
                    Ok(Ok(out)) if out.status.success() => {
                        let stdout = String::from_utf8_lossy(&out.stdout).trim().to_string();
                        if !stdout.is_empty() {
                            return Ok(stdout);
                        }
                        format!("OpenCode model {} returned empty output", model)
                    }
                    Ok(Ok(out)) => {
                        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
                        let stdout = String::from_utf8_lossy(&out.stdout).trim().to_string();
                        let detail = if !stderr.is_empty() { stderr } else { stdout };
                        app_logger::warn(
                            "OpenCodeProvider::run_opencode_text",
                            &format!("model={} failed: {}", model, detail),
                        );
                        detail
                    }
                    Ok(Err(e)) => format!("failed to spawn opencode: {}", e),
                    Err(_) => format!("opencode timed out after {}s", timeout_secs),
                };

            let fallback_reason = classify_fallback_reason(&err_detail);
            last_err = err_detail;
            if idx == 0 {
                if let (Some(reason), Some(next_model)) = (fallback_reason, models_to_try.get(1)) {
                    let warn_msg = format_fallback_log(model, next_model, reason);
                    app_logger::warn("OpenCodeProvider::run_opencode_text", &warn_msg);
                    logs.push(JobLog::now("warn", warn_msg));
                    continue;
                }
            }
            break;
        }

        Err(last_err)
    }

    async fn fetch_remote_go_quota(
        &self,
        opencode_token: Option<&str>,
    ) -> (
        bool,
        String,
        Option<String>,
        Option<OpenCodeQuotaWindow>,
        Option<OpenCodeQuotaWindow>,
        Option<OpenCodeQuotaWindow>,
    ) {
        let token = opencode_token.map(str::trim).unwrap_or("");
        if token.is_empty() {
            return (
                false,
                "unavailable".to_string(),
                Some(
                    "Configure an OpenCode API token to check remote quotas (5h, weekly and monthly)."
                        .to_string(),
                ),
                None,
                None,
                None,
            );
        }

        let mut last_status_msg =
            "Could not check the OpenCode Go quota with the current token.".to_string();

        for url in OPENCODE_GO_USAGE_URLS {
            let resp = match self
                .http
                .get(url)
                .bearer_auth(token)
                .header("Accept", "application/json")
                .send()
                .await
            {
                Ok(r) => r,
                Err(err) => {
                    last_status_msg = format!("Network error while querying OpenCode Go: {}", err);
                    continue;
                }
            };

            let status_code = resp.status();
            let body = resp.text().await.unwrap_or_default();

            if status_code.is_success() {
                if let Some((rolling_5h, weekly, monthly)) = parse_opencode_go_usage_json(&body) {
                    return (
                        true,
                        "opencode-go".to_string(),
                        None,
                        rolling_5h,
                        weekly,
                        monthly,
                    );
                }
                last_status_msg =
                    "Unexpected response from the OpenCode Go quota API.".to_string();
                continue;
            }

            if status_code.as_u16() == 401 || status_code.as_u16() == 403 {
                last_status_msg = "The configured key does not belong to an OpenCode Go subscription with remote quotas (5h/weekly/monthly) or is not authorized."
                    .to_string();
                break;
            }

            last_status_msg = format!(
                "The OpenCode Go quota API returned HTTP {}.",
                status_code.as_u16()
            );
        }

        (
            false,
            "unavailable".to_string(),
            Some(last_status_msg),
            None,
            None,
            None,
        )
    }

    async fn fetch_local_cli_stats(&self, opencode_token: Option<&str>) -> Option<OpenCodeLocalStats> {
        if !Self::detect_opencode_cli_at(&self.opencode_bin).await {
            return None;
        }
        let mut cmd = Command::new(&self.opencode_bin);
        cmd.args(["stats", "--standalone", "--all", "--cost", "--json"]);
        let tok = opencode_token.unwrap_or("").trim();
        Self::apply_opencode_env(&mut cmd, &self.opencode_home, tok);

        let out = tokio::time::timeout(Duration::from_secs(10), cmd.output())
            .await
            .ok()?
            .ok()?;
        if !out.status.success() {
            return None;
        }
        let stdout = String::from_utf8_lossy(&out.stdout);
        parse_opencode_stats_json(&stdout)
    }

    async fn fetch_awesome_catalog_context(&self, game: &Game) -> (String, Vec<String>) {
        let resp = match self.http.get(AWESOME_SWITCH_RECOMP_URL).send().await {
            Ok(r) if r.status().is_success() => r,
            _ => return (String::new(), Vec::new()),
        };
        let Ok(body) = resp.text().await else {
            return (String::new(), Vec::new());
        };

        let mut matched_lines = Vec::new();
        let mut catalog_repos = Vec::new();
        let mut in_table = false;

        for line in body.lines() {
            if line.starts_with("## Find your game") {
                in_table = true;
            } else if in_table && line.starts_with("## ") {
                in_table = false;
            }

            let kw_hit = text_matches_game(&game.title, &game.title_id, line)
                && (game.console_id != ConsoleId::Switch2
                    || line_mentions_switch2(&line.to_ascii_lowercase()));
            if in_table || kw_hit {
                if matched_lines.len() < 80 {
                    matched_lines.push(line.to_string());
                }
                if kw_hit {
                    for repo in extract_github_repo_slugs(line) {
                        if !catalog_repos.contains(&repo) {
                            catalog_repos.push(repo);
                        }
                    }
                }
            }
        }

        (matched_lines.join("\n"), catalog_repos)
    }

    async fn fetch_repo_dossier(
        &self,
        full_name: &str,
        github_token: Option<&str>,
    ) -> Option<CandidateDossier> {
        let mut req = self
            .http
            .get(format!("https://api.github.com/repos/{}", full_name));
        if let Some(tok) = github_token.filter(|t| !t.trim().is_empty()) {
            req = req.bearer_auth(tok.trim());
        }
        let resp = req.send().await.ok()?;
        if !resp.status().is_success() {
            return None;
        }
        let repo = resp.json::<GithubRepoItem>().await.ok()?;
        Some(self.enrich_candidate(repo, github_token).await)
    }

    async fn enrich_candidate(
        &self,
        repo: GithubRepoItem,
        github_token: Option<&str>,
    ) -> CandidateDossier {
        let branch = repo
            .default_branch
            .clone()
            .unwrap_or_else(|| "main".to_string());

        // Fetch latest release (tag + Windows asset hints)
        let mut release_tag = None;
        let mut release_assets = Vec::new();
        let mut rel_req = self.http.get(format!(
            "https://api.github.com/repos/{}/releases/latest",
            repo.full_name
        ));
        if let Some(tok) = github_token.filter(|t| !t.trim().is_empty()) {
            rel_req = rel_req.bearer_auth(tok.trim());
        }
        if let Ok(resp) = rel_req.send().await {
            if resp.status().is_success() {
                if let Ok(rel) = resp.json::<GithubRelease>().await {
                    release_tag = Some(rel.tag_name);
                    release_assets = rel
                        .assets
                        .into_iter()
                        .map(|a| a.name)
                        .take(8)
                        .collect();
                }
            }
        }

        // Fetch latest commit SHA on default branch
        let mut commit_sha = repo
            .pushed_at
            .as_deref()
            .unwrap_or("main")
            .chars()
            .take(10)
            .collect::<String>();
        let mut commit_req = self.http.get(format!(
            "https://api.github.com/repos/{}/commits/{}",
            repo.full_name, branch
        ));
        if let Some(tok) = github_token.filter(|t| !t.trim().is_empty()) {
            commit_req = commit_req.bearer_auth(tok.trim());
        }
        if let Ok(resp) = commit_req.send().await {
            if resp.status().is_success() {
                if let Ok(c) = resp.json::<GithubCommit>().await {
                    if c.sha.len() >= 7 {
                        commit_sha = c.sha[..7].to_string();
                    }
                }
            }
        }

        // Fetch README excerpt from raw GitHub
        let readme_url = format!(
            "https://raw.githubusercontent.com/{}/{}/README.md",
            repo.full_name, branch
        );
        let readme_excerpt = match self.http.get(&readme_url).send().await {
            Ok(r) if r.status().is_success() => r
                .text()
                .await
                .unwrap_or_default()
                .chars()
                .take(1800)
                .collect::<String>(),
            _ => String::new(),
        };

        CandidateDossier {
            full_name: repo.full_name,
            html_url: repo.html_url,
            description: repo.description.unwrap_or_default(),
            language: repo.language.unwrap_or_else(|| "Unknown".to_string()),
            stars: repo.stargazers_count.unwrap_or(0),
            default_branch: branch,
            release_tag,
            release_assets,
            commit_sha,
            readme_excerpt,
        }
    }

    async fn gather_candidates(
        &self,
        game: &Game,
        enabled_targets: &[TargetOs],
        catalog_repos: &[String],
        github_token: Option<&str>,
    ) -> Vec<CandidateDossier> {
        let mut by_name: HashMap<String, GithubRepoItem> = HashMap::new();
        let queries = build_search_queries_for_targets(game, enabled_targets);

        for q in queries {
            let mut req = self
                .http
                .get("https://api.github.com/search/repositories")
                .query(&[("q", q.as_str()), ("sort", "stars"), ("per_page", "5")]);

            if let Some(tok) = github_token.filter(|t| !t.trim().is_empty()) {
                req = req.bearer_auth(tok.trim());
            }

            let resp = match req.send().await {
                Ok(r) => r,
                Err(e) => {
                    app_logger::warn(
                        "OpenCodeProvider::gather_candidates",
                        &format!("GitHub API unreachable: {}", e),
                    );
                    break;
                }
            };

            if !resp.status().is_success() {
                app_logger::warn(
                    "OpenCodeProvider::gather_candidates",
                    &format!("GitHub API status {} for query '{}'", resp.status(), q),
                );
                if resp.status().as_u16() == 403 {
                    break;
                }
                continue;
            }

            if let Ok(parsed) = resp.json::<GithubSearchResponse>().await {
                for item in parsed.items {
                    if is_obvious_non_game_repo(&item) {
                        continue;
                    }
                    by_name.entry(item.full_name.clone()).or_insert(item);
                }
            }
        }

        let mut dossiers = Vec::new();
        let mut seen = HashSet::new();

        // Prioritize catalog repos first (high signal)
        for slug in catalog_repos.iter().take(4) {
            if seen.insert(slug.to_ascii_lowercase()) {
                if let Some(existing) = by_name.remove(slug) {
                    dossiers.push(self.enrich_candidate(existing, github_token).await);
                } else if let Some(d) = self.fetch_repo_dossier(slug, github_token).await {
                    dossiers.push(d);
                }
            }
        }

        let mut remaining: Vec<GithubRepoItem> = by_name.into_values().collect();
        remaining.sort_by(|a, b| {
            b.stargazers_count
                .unwrap_or(0)
                .cmp(&a.stargazers_count.unwrap_or(0))
        });

        for item in remaining {
            if dossiers.len() >= 10 {
                break;
            }
            if seen.insert(item.full_name.to_ascii_lowercase()) {
                dossiers.push(self.enrich_candidate(item, github_token).await);
            }
        }

        dossiers
    }

    #[allow(clippy::too_many_arguments)]
    async fn evaluate_candidates_with_opencode_for_target(
        &self,
        game: &Game,
        target_os: TargetOs,
        catalog_excerpt: &str,
        candidates: &[CandidateDossier],
        opencode_token: &str,
        opencode_model: Option<&str>,
        opencode_fallback_model: Option<&str>,
        logs: &mut Vec<JobLog>,
    ) -> Result<AiTriageDecision, String> {
        let mut candidate_summary = String::new();
        for (idx, c) in candidates.iter().enumerate() {
            candidate_summary.push_str(&format!(
                "\n--- Candidate {} ---\nRepo: {}\nURL: {}\nLanguage: {} | Stars: {} | Commit: {} | Latest Release: {:?}\nRelease Assets: {:?}\nDescription: {}\nREADME excerpt:\n{}\n",
                idx + 1,
                c.full_name,
                c.html_url,
                c.language,
                c.stars,
                c.commit_sha,
                c.release_tag,
                c.release_assets,
                c.description,
                c.readme_excerpt.chars().take(900).collect::<String>(),
            ));
        }

        let console_name = game.console_id.display_name();
        let console_rule = match game.console_id {
            ConsoleId::Switch2 => "3. The user uploaded a Nintendo Switch 2 dump. Prefer open-source Nintendo Switch 2 decompilation or static recompilation projects (or multi-generation projects that explicitly support Switch 2). Do NOT falsely match Switch 1-only repositories that do not support the Switch 2 edition.",
            ConsoleId::Switch => "3. The user uploaded a Nintendo Switch (Switch 1) dump. Do NOT falsely match Nintendo Switch 2-only projects unless the repository explicitly supports Switch 1 dumps; if a repo targets a specific game update or edition, note the requirement clearly in compatibility_note.",
            _ => "3. Only match repositories that explicitly target this game's console platform.",
        };
        let platform_criteria = match target_os {
            TargetOs::Windows => "Target OS: Windows x64 portable (cross-compiled from Linux with mingw-w64 / x86_64-pc-windows-gnu or official Windows portable binaries). Reject projects that have zero Windows/PC support.",
            TargetOs::Linux => "Target OS: Native Linux x86_64 portable (CMake/Ninja/Cargo/Make with SDL/Vulkan/OpenGL, no Win32/DirectX/MSVC lock-in). Prefer repos or active forks with explicit Linux support.",
            TargetOs::Steamdeck => "Target OS: Steam Deck / SteamOS (Arch-based Linux x86_64, AMD Zen 2 + RDNA 2 / RADV Vulkan, 1280x800 handheld, gamepad support). Prefer Steam Deck-optimized ports/forks or clean native Linux Vulkan+SDL ports; reject Win32/Direct3D-only projects.",
            TargetOs::Macos => "Target OS: macOS native portable build (Apple Silicon / x86_64). Only match if the repo documents macOS support.",
        };

        let prompt = format!(
            "You are Recompilerr's discovery analyst. Evaluate whether ANY candidate repository below is a GENUINE static recompilation, decompilation, or native port project specifically for the user's {console_name} game AND compatible with the specific target platform below.\n\
             \n\
             USER GAME:\n\
             - Console: {console_name} ({console_id})\n\
             - Title: {title}\n\
             - TitleID: {title_id}\n\
             - Uploaded Archive: {rom_name}\n\
             - {platform_criteria}\n\
             \n\
             AWESOME-SWITCH-RECOMP CATALOG EXCERPT:\n\
             {catalog}\n\
             \n\
             GITHUB CANDIDATES:\n\
             {candidates}\n\
             \n\
             RULES:\n\
             1. Only set \"found\": true if a candidate is a real static recompilation / decompilation / native port for THIS EXACT game AND viable on {target_display} (do NOT match Mario Kart World for Mario Kart 8 Deluxe, do NOT match emulators or unrelated libraries, do NOT pick a Windows-only Win32/DirectX repo for Linux/Steam Deck if it cannot build on Linux).\n\
             2. If multiple candidates match the game, pick the BEST candidate specifically for {target_display} (e.g., an active Linux/Steam Deck fork over a Windows-only upstream, or the canonical repo if it supports all targets well).\n\
             {console_rule}\n\
             4. Infer the REAL build system from the language and README (Rust Cargo, CMake/Ninja, Makefile, Python, or prebuilt launcher/recompiler). Never invent CMake if the repo is Rust. In \"command\", keep the project's own build flags: never raise its optimization level or add LTO.\n\
             5. Provide a concise English \"selection_reason\" explaining why this repo was chosen (or why none matched) for {target_display}.\n\
             6. Reply ONLY with a single raw JSON object (no markdown, no explanation outside JSON) matching this schema:\n\
             {{\"found\":bool,\"repo_full_name\":string|null,\"repo_url\":string|null,\"version\":string|null,\"commit_hash\":string|null,\"deps\":string|null,\"command\":string|null,\"packaging\":string|null,\"selection_reason\":string|null,\"compatibility_note\":string|null,\"improvements\":[string]}}",
            console_name = console_name,
            console_id = game.console_id.as_str(),
            console_rule = console_rule,
            title = game.title,
            title_id = game.title_id,
            rom_name = game.rom_file_name.as_deref().unwrap_or("unknown.zip"),
            platform_criteria = platform_criteria,
            target_display = target_os.display_name(),
            catalog = if catalog_excerpt.is_empty() {
                "(unavailable)"
            } else {
                catalog_excerpt
            },
            candidates = if candidate_summary.is_empty() {
                "(no GitHub candidates returned)"
            } else {
                &candidate_summary
            },
        );

        let isolated_home = self
            .opencode_home
            .join(format!("discover-{}", target_os.as_str()));
        let fallback_setting = opencode_fallback_model.unwrap_or(FALLBACK_AUTO);
        let raw = self
            .run_opencode_text_in(
                &isolated_home,
                &prompt,
                opencode_token,
                opencode_model,
                Some(fallback_setting),
                180,
                logs,
            )
            .await?;
        let json_str = extract_json_object(&raw)
            .ok_or_else(|| format!("OpenCode did not return valid JSON: {}", raw))?;
        serde_json::from_str::<AiTriageDecision>(json_str)
            .map_err(|e| format!("failed to parse OpenCode JSON ({}): {}", e, json_str))
    }
}

impl Default for OpenCodeProvider {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Debug, Deserialize)]
struct GithubSearchResponse {
    items: Vec<GithubRepoItem>,
}

#[derive(Debug, Deserialize)]
struct GithubRepoItem {
    full_name: String,
    html_url: String,
    description: Option<String>,
    language: Option<String>,
    stargazers_count: Option<u64>,
    default_branch: Option<String>,
    pushed_at: Option<String>,
}

#[derive(Debug, Deserialize)]
struct GithubRelease {
    tag_name: String,
    #[serde(default)]
    assets: Vec<GithubReleaseAsset>,
}

#[derive(Debug, Deserialize)]
struct GithubReleaseAsset {
    name: String,
}

#[derive(Debug, Deserialize)]
struct GithubCommit {
    sha: String,
}

#[derive(Debug, Clone)]
struct CandidateDossier {
    full_name: String,
    html_url: String,
    description: String,
    language: String,
    stars: u64,
    default_branch: String,
    release_tag: Option<String>,
    release_assets: Vec<String>,
    commit_sha: String,
    readme_excerpt: String,
}

#[derive(Debug, Deserialize)]
struct AiTriageDecision {
    found: bool,
    repo_full_name: Option<String>,
    repo_url: Option<String>,
    version: Option<String>,
    commit_hash: Option<String>,
    deps: Option<String>,
    command: Option<String>,
    packaging: Option<String>,
    selection_reason: Option<String>,
    compatibility_note: Option<String>,
    #[serde(default)]
    improvements: Vec<String>,
}

pub fn build_game_keywords(title: &str) -> Vec<String> {
    let clean = title
        .to_ascii_lowercase()
        .replace([':', '-', '_', '+', '(', ')', '[', ']', '\''], " ");
    let stop: HashSet<&str> = [
        "the", "of", "and", "for", "nintendo", "switch", "edition", "deluxe", "definitive",
        "remastered", "hd", "tv", "super",
    ]
    .into_iter()
    .collect();

    let words: Vec<String> = clean
        .split_whitespace()
        .filter(|w| w.len() >= 2 && !stop.contains(*w))
        .map(|w| w.to_string())
        .collect();

    let mut out = Vec::new();
    let trimmed = clean.split_whitespace().collect::<Vec<_>>().join(" ");
    if !trimmed.is_empty() {
        out.push(trimmed);
    }

    // Acronym from all significant words (e.g. "Super Mario Party Jamboree" -> "smpj", "Mario Kart 8 Deluxe" -> "mk8dx")
    let all_words: Vec<&str> = clean.split_whitespace().collect();
    if all_words.len() >= 2 {
        let acro: String = all_words
            .iter()
            .filter_map(|w| w.chars().next())
            .collect();
        if acro.len() >= 3 {
            out.push(acro);
        }
    }
    if clean.contains("mario kart 8") {
        out.push("mk8dx".to_string());
        out.push("mk8".to_string());
    }
    if clean.contains("breath of the wild") {
        out.push("botw".to_string());
    }
    if clean.contains("tears of the kingdom") {
        out.push("totk".to_string());
    }
    if clean.contains("smash") && clean.contains("ultimate") {
        out.push("ssbu".to_string());
        out.push("opensmash".to_string());
    }
    for w in words {
        if w.len() >= 5 && !out.contains(&w) {
            out.push(w);
        }
    }
    out
}

pub fn build_search_queries(game: &Game) -> Vec<String> {
    build_search_queries_for_targets(game, &[TargetOs::Windows])
}

pub fn build_search_queries_for_targets(game: &Game, targets: &[TargetOs]) -> Vec<String> {
    let clean = game
        .title
        .replace([':', '+', '(', ')', '[', ']'], " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let lower = clean.to_ascii_lowercase();

    if game.console_id == ConsoleId::Switch2 {
        let mut queries = vec![
            format!("\"{}\" recomp OR decomp", game.title_id),
            format!("{} \"switch 2\" OR switch2 recomp OR decomp", clean),
            format!("\"{}\" switch2 OR ns2 recompilation OR decompilation", clean),
        ];
        let words: Vec<&str> = lower.split_whitespace().collect();
        if words.len() >= 2 {
            let acro: String = words.iter().filter_map(|w| w.chars().next()).collect();
            if acro.len() >= 3 {
                queries.push(format!("{} switch2 recomp OR decomp", acro));
            }
        }
        return queries;
    }

    let mut queries = vec![
        format!("\"{}\" recomp OR recompilation", game.title_id),
        format!("{} switch recomp", clean),
        format!("\"{}\" recompilation", clean),
    ];

    if targets.iter().any(|t| t.is_linux_based()) {
        queries.push(format!("{} linux OR steamdeck OR vulkan port OR recomp", clean));
    }

    if lower.contains("mario kart 8") {
        queries.push("mk8dx recomp OR \"mk8-recomp\" OR \"MK8-online\"".to_string());
    } else if lower.contains("jamboree") {
        queries.push("SMPJ recomp OR \"Mario Party Jamboree\" recomp".to_string());
    } else {
        let words: Vec<&str> = lower.split_whitespace().collect();
        if words.len() >= 2 {
            let acro: String = words.iter().filter_map(|w| w.chars().next()).collect();
            if acro.len() >= 3 {
                queries.push(format!("{} switch recomp", acro));
            }
        }
    }

    queries
}

fn is_obvious_non_game_repo(item: &GithubRepoItem) -> bool {
    let hay = format!(
        "{} {}",
        item.full_name.to_ascii_lowercase(),
        item.description
            .as_deref()
            .unwrap_or("")
            .to_ascii_lowercase()
    );
    hay.contains("react")
        || hay.contains("higher-order components")
        || hay.contains("npm package")
        || hay.contains("awesome-switch-recomp")
}

fn extract_github_repo_slugs(line: &str) -> Vec<String> {
    let mut slugs = Vec::new();
    let needle = "https://github.com/";
    let mut rest = line;
    while let Some(pos) = rest.find(needle) {
        rest = &rest[pos + needle.len()..];
        let mut parts = rest.split(['/', ')', ' ', '"', '\'', '#', '?']);
        if let (Some(owner), Some(repo)) = (parts.next(), parts.next()) {
            if !owner.is_empty()
                && !repo.is_empty()
                && owner != "AIshihzong"
                && !repo.eq_ignore_ascii_case("issues")
            {
                let slug = format!("{}/{}", owner, repo);
                if !slugs.contains(&slug) {
                    slugs.push(slug);
                }
            }
        }
    }
    slugs
}

pub fn extract_json_object(raw: &str) -> Option<&str> {
    let start = raw.find('{')?;
    let end = raw.rfind('}')?;
    if end > start {
        Some(&raw[start..=end])
    } else {
        None
    }
}

pub fn text_matches_game(title: &str, title_id: &str, haystack: &str) -> bool {
    let hay_lower = haystack.to_ascii_lowercase();
    let tid_lower = title_id.trim().to_ascii_lowercase();
    if tid_lower.len() >= 8 && hay_lower.contains(&tid_lower) {
        return true;
    }

    let clean_title = title
        .to_ascii_lowercase()
        .replace([':', '-', '_', '+', '(', ')', '[', ']', '\'', '!', '?', '.', ','], " ");
    let norm_title = clean_title.split_whitespace().collect::<Vec<_>>().join(" ");
    let hay_norm = hay_lower
        .replace([':', '-', '_', '+', '(', ')', '[', ']', '\'', '!', '?', '.', ',', '/', '|'], " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");

    if norm_title.len() >= 4 && hay_norm.contains(&norm_title) {
        return true;
    }

    let hay_tokens: HashSet<&str> = hay_norm.split_whitespace().collect();

    // Check distinctive game acronyms as whole tokens (never substring matches)
    let mut acronyms: Vec<String> = Vec::new();
    let all_words: Vec<&str> = clean_title.split_whitespace().collect();
    if all_words.len() >= 3 {
        let acro: String = all_words.iter().filter_map(|w| w.chars().next()).collect();
        if acro.len() >= 4 {
            acronyms.push(acro);
        }
    }
    if norm_title.contains("mario kart 8") {
        acronyms.push("mk8dx".to_string());
        acronyms.push("mk8".to_string());
    }
    if norm_title.contains("breath of the wild") {
        acronyms.push("botw".to_string());
    }
    if norm_title.contains("tears of the kingdom") {
        acronyms.push("totk".to_string());
    }
    if norm_title.contains("smash") && norm_title.contains("ultimate") {
        acronyms.push("ssbu".to_string());
        acronyms.push("opensmash".to_string());
    }
    if acronyms.iter().any(|a| hay_tokens.contains(a.as_str())) {
        return true;
    }

    // If the title contains a standalone sequel number (e.g. "mario kart 8"), require that number
    // adjacent to its preceding word ("kart 8") rather than matching an unrelated "8" anywhere.
    for pair in all_words.windows(2) {
        if pair[1].chars().all(|c| c.is_ascii_digit()) {
            let phrase = format!("{} {}", pair[0], pair[1]);
            if !hay_norm.contains(&phrase) {
                return false;
            }
        }
    }

    // Require ALL significant words of the title
    let stop: HashSet<&str> = [
        "the", "of", "and", "for", "nintendo", "switch", "edition", "deluxe", "definitive",
        "remastered", "hd", "tv", "super", "dx",
    ]
    .into_iter()
    .collect();

    let sig_words: Vec<&str> = all_words
        .into_iter()
        .filter(|w| !stop.contains(*w) && w.len() >= 2)
        .collect();

    if sig_words.is_empty() {
        return false;
    }

    sig_words.iter().all(|w| hay_tokens.contains(*w))
}

fn line_mentions_switch2(hay_low: &str) -> bool {
    hay_low.contains("switch 2")
        || hay_low.contains("switch2")
        || hay_low.contains("switch-2")
        || hay_low.contains("switch_2")
        || hay_low
            .split(|c: char| !c.is_ascii_alphanumeric())
            .any(|tok| matches!(tok, "ns2" | "sw2" | "nx2"))
}

/// Checks that a candidate repository matches the game's console generation, preventing
/// cross-generation false positives between Nintendo Switch (Switch 1) and Nintendo Switch 2.
pub fn candidate_matches_console(console_id: ConsoleId, title_id: &str, hay_low: &str) -> bool {
    let tid_low = title_id.trim().to_ascii_lowercase();
    let mentions_tid = tid_low.len() >= 8 && hay_low.contains(&tid_low);
    let mentions_sw2 = line_mentions_switch2(hay_low);

    match console_id {
        ConsoleId::Switch2 => mentions_sw2 || mentions_tid,
        ConsoleId::Switch => {
            if !mentions_sw2 {
                return true;
            }
            // Allow multi-gen repos that explicitly support Switch 1 or match the Switch 1 TitleID.
            mentions_tid
                || hay_low.contains("switch 1")
                || hay_low.contains("switch1")
                || hay_low.contains("original switch")
                || hay_low.contains("switch 1 & 2")
                || hay_low.contains("switch 1/2")
        }
        _ => true,
    }
}

fn candidate_matches_target(c: &CandidateDossier, target_os: TargetOs) -> bool {
    let full_hay_low = format!(
        "{} {} {} {:?}",
        c.full_name, c.description, c.readme_excerpt, c.release_assets
    )
    .to_ascii_lowercase();

    let is_windows_only = full_hay_low.contains("windows only")
        || full_hay_low.contains("windows-only")
        || (full_hay_low.contains("direct3d") && !full_hay_low.contains("vulkan") && !full_hay_low.contains("linux"));

    match target_os {
        TargetOs::Windows => {
            full_hay_low.contains("windows")
                || full_hay_low.contains("win64")
                || full_hay_low.contains("pc")
                || full_hay_low.contains("x64")
        }
        TargetOs::Linux => {
            if is_windows_only {
                return false;
            }
            full_hay_low.contains("linux")
                || full_hay_low.contains("vulkan")
                || full_hay_low.contains("sdl")
                || full_hay_low.contains("cmake")
                || full_hay_low.contains("cargo")
                || full_hay_low.contains("cross-platform")
        }
        TargetOs::Steamdeck => {
            if is_windows_only {
                return false;
            }
            full_hay_low.contains("steam deck")
                || full_hay_low.contains("steamdeck")
                || full_hay_low.contains("steamos")
                || full_hay_low.contains("linux")
                || full_hay_low.contains("vulkan")
                || full_hay_low.contains("sdl")
        }
        TargetOs::Macos => full_hay_low.contains("macos") || full_hay_low.contains("osx"),
    }
}

fn candidate_platform_score(c: &CandidateDossier, target_os: TargetOs) -> u64 {
    let hay = format!("{} {} {}", c.full_name, c.description, c.readme_excerpt).to_ascii_lowercase();
    let mut bonus = 0u64;
    match target_os {
        TargetOs::Windows => {
            if hay.contains("windows") || hay.contains("win64") {
                bonus += 500;
            }
        }
        TargetOs::Linux => {
            if hay.contains("linux") {
                bonus += 800;
            }
            if hay.contains("vulkan") || hay.contains("sdl") {
                bonus += 300;
            }
        }
        TargetOs::Steamdeck => {
            if hay.contains("steam deck") || hay.contains("steamdeck") || hay.contains("steamos") {
                bonus += 1500;
            }
            if hay.contains("linux") && hay.contains("vulkan") {
                bonus += 600;
            }
        }
        TargetOs::Macos => {
            if hay.contains("macos") {
                bonus += 800;
            }
        }
    }
    bonus + c.stars
}

fn deterministic_pick_candidate_for_target<'a>(
    game: &Game,
    target_os: TargetOs,
    candidates: &'a [CandidateDossier],
) -> Option<&'a CandidateDossier> {
    candidates
        .iter()
        .filter(|c| {
            let readme_head: String = c.readme_excerpt.lines().take(5).collect::<Vec<_>>().join(" ");
            let identity_hay = format!("{} {} {}", c.full_name, c.description, readme_head);
            let full_hay_low = format!("{} {}", identity_hay, c.readme_excerpt).to_ascii_lowercase();
            let is_recomp = full_hay_low.contains("recomp")
                || full_hay_low.contains("decomp")
                || full_hay_low.contains("native pc")
                || full_hay_low.contains("native port")
                || full_hay_low.contains("static recompilation");
            let matches_game = text_matches_game(&game.title, &game.title_id, &identity_hay);
            let matches_console =
                candidate_matches_console(game.console_id, &game.title_id, &full_hay_low);
            is_recomp && matches_game && matches_console && candidate_matches_target(c, target_os)
        })
        .max_by_key(|c| candidate_platform_score(c, target_os))
}

fn infer_strategy_for_candidate_and_target(
    c: &CandidateDossier,
    target_os: TargetOs,
) -> BuildStrategy {
    let lang = c.language.to_ascii_lowercase();
    let readme_low = c.readme_excerpt.to_ascii_lowercase();
    let is_rust = lang == "rust" || readme_low.contains("cargo") || readme_low.contains("pure-rust");
    let is_cmake = readme_low.contains("cmake") || lang == "c++" || lang == "c";

    match target_os {
        TargetOs::Windows => {
            if is_rust {
                BuildStrategy {
                    deps: "OpenCode Agent + Rust (Cargo) + x86_64-pc-windows-gnu + mingw-w64"
                        .to_string(),
                    command: "opencode-agent".to_string(),
                    packaging: "OpenCode inspects the Rust repo, builds the Windows x64 binaries and packages a portable .zip.".to_string(),
                }
            } else if is_cmake {
                BuildStrategy {
                    deps: "OpenCode Agent + Clang + CMake + Ninja + mingw-w64".to_string(),
                    command: "opencode-agent".to_string(),
                    packaging: "OpenCode inspects the C/C++ repo, builds the Windows x64 target and packages a portable .zip.".to_string(),
                }
            } else {
                BuildStrategy {
                    deps: format!("OpenCode Agent + {} toolchain + mingw-w64", c.language),
                    command: "opencode-agent".to_string(),
                    packaging: "OpenCode analyzes the README and runs the portable build flow for Windows.".to_string(),
                }
            }
        }
        TargetOs::Linux => {
            if is_rust {
                BuildStrategy {
                    deps: "OpenCode Agent + Rust (Cargo) + patchelf + SDL/Vulkan".to_string(),
                    command: "opencode-agent".to_string(),
                    packaging: "OpenCode builds a native generic x86_64 Linux ELF binary with bundled shared libs and portable launcher.".to_string(),
                }
            } else if is_cmake {
                BuildStrategy {
                    deps: "OpenCode Agent + Clang + CMake + Ninja + patchelf + SDL/Vulkan"
                        .to_string(),
                    command: "opencode-agent".to_string(),
                    packaging: "OpenCode builds the native Linux x86_64 C/C++ target in build-linux and bundles portable libraries.".to_string(),
                }
            } else {
                BuildStrategy {
                    deps: format!("OpenCode Agent + {} Linux toolchain + patchelf", c.language),
                    command: "opencode-agent".to_string(),
                    packaging: "OpenCode analyzes the README and packages a self-contained portable Linux x86_64 archive.".to_string(),
                }
            }
        }
        TargetOs::Steamdeck => {
            if is_rust {
                BuildStrategy {
                    deps: "OpenCode Agent + Rust (Cargo · Zen 2) + patchelf + RADV Vulkan"
                        .to_string(),
                    command: "opencode-agent".to_string(),
                    packaging: "OpenCode compiles for Steam Deck (SteamOS / Zen 2 / Vulkan 1280x800) in target-steamdeck with portable launcher.".to_string(),
                }
            } else if is_cmake {
                BuildStrategy {
                    deps: "OpenCode Agent + Clang + CMake + Ninja (Zen 2) + patchelf + Vulkan"
                        .to_string(),
                    command: "opencode-agent".to_string(),
                    packaging: "OpenCode builds for Steam Deck in build-steamdeck with RADV Vulkan, gamepad ergonomics, and portable saves.".to_string(),
                }
            } else {
                BuildStrategy {
                    deps: format!("OpenCode Agent + {} SteamOS toolchain + patchelf", c.language),
                    command: "opencode-agent".to_string(),
                    packaging: "OpenCode builds a Steam Deck portable archive configured for SteamOS Gaming Mode.".to_string(),
                }
            }
        }
        TargetOs::Macos => BuildStrategy {
            deps: format!("OpenCode Agent + {} macOS toolchain", c.language),
            command: "opencode-agent".to_string(),
            packaging: "Portable macOS bundle (.zip).".to_string(),
        },
    }
}

pub fn parse_opencode_go_usage_json(
    raw: &str,
) -> Option<(
    Option<OpenCodeQuotaWindow>,
    Option<OpenCodeQuotaWindow>,
    Option<OpenCodeQuotaWindow>,
)> {
    let val: serde_json::Value = serde_json::from_str(raw).ok()?;
    let root = val.get("usage").unwrap_or(&val);

    let parse_window = |obj: &serde_json::Value| -> Option<OpenCodeQuotaWindow> {
        let used = obj
            .get("percent")
            .or_else(|| obj.get("usedPercent"))
            .or_else(|| obj.get("usagePercent"))
            .or_else(|| obj.get("used_percent"))
            .and_then(|v| v.as_f64())?
            .clamp(0.0, 100.0);
        let remaining = (100.0 - used).clamp(0.0, 100.0);
        let status = obj
            .get("status")
            .and_then(|v| v.as_str())
            .map(String::from)
            .unwrap_or_else(|| {
                if remaining <= 0.0 {
                    "exceeded".to_string()
                } else if remaining <= 20.0 {
                    "warning".to_string()
                } else {
                    "ok".to_string()
                }
            });
        let resets_at = obj
            .get("resetsAt")
            .or_else(|| obj.get("resets_at"))
            .and_then(|v| v.as_str())
            .map(String::from)
            .or_else(|| {
                obj.get("resetInSec")
                    .or_else(|| obj.get("reset_in_sec"))
                    .and_then(|v| v.as_i64())
                    .map(|secs| (Utc::now() + chrono::Duration::seconds(secs)).to_rfc3339())
            });
        Some(OpenCodeQuotaWindow {
            status,
            used_percent: (used * 10.0).round() / 10.0,
            remaining_percent: (remaining * 10.0).round() / 10.0,
            resets_at,
        })
    };

    let rolling = root
        .get("rolling")
        .or_else(|| root.get("rolling5h"))
        .or_else(|| root.get("fiveHour"))
        .or_else(|| root.get("five_hour"))
        .and_then(parse_window);
    let weekly = root.get("weekly").and_then(parse_window);
    let monthly = root.get("monthly").and_then(parse_window);

    if rolling.is_none() && weekly.is_none() && monthly.is_none() {
        return None;
    }

    Some((rolling, weekly, monthly))
}

pub fn parse_opencode_stats_json(raw: &str) -> Option<OpenCodeLocalStats> {
    let json_slice = extract_json_object(raw).unwrap_or(raw);
    let val: serde_json::Value = serde_json::from_str(json_slice).ok()?;
    let tokens = val.get("tokens");
    let cache = tokens.and_then(|t| t.get("cache"));

    Some(OpenCodeLocalStats {
        sessions: val.get("sessions").and_then(|v| v.as_u64()).unwrap_or(0),
        prompts: val.get("prompts").and_then(|v| v.as_u64()).unwrap_or(0),
        input_tokens: tokens
            .and_then(|t| t.get("input"))
            .and_then(|v| v.as_u64())
            .unwrap_or(0),
        output_tokens: tokens
            .and_then(|t| t.get("output"))
            .and_then(|v| v.as_u64())
            .unwrap_or(0),
        reasoning_tokens: tokens
            .and_then(|t| t.get("reasoning"))
            .and_then(|v| v.as_u64())
            .unwrap_or(0),
        cache_read_tokens: cache
            .and_then(|c| c.get("read"))
            .and_then(|v| v.as_u64())
            .unwrap_or(0),
        cost_usd: val.get("cost").and_then(|v| v.as_f64()).unwrap_or(0.0),
    })
}

pub fn curated_fallback_models() -> Vec<String> {
    vec![
        "opencode/big-pickle",
        "opencode/deepseek-v4.1-flash-free",
        "opencode/mimo-v2.6-flash-free",
        "opencode/nemotron-3.5-super-vl-free",
        "opencode/nemotron-3.5-lightning-free",
        "opencode/flint-v1.1-free",
        "opencode-go/deepseek-v4.1-flash",
        "opencode-go/deepseek-v4-pro",
        "opencode-go/claude-haiku-5-5",
        "opencode-go/gpt-5.6-luna",
        "opencode-go/gpt-6-luna",
        "opencode-go/kimi-k3.1-pro",
        "opencode-go/qwen3.8-max",
        "opencode-go/glm-5.4",
    ]
    .into_iter()
    .map(String::from)
    .collect()
}

pub fn parse_opencode_models_output(raw: &str) -> Vec<String> {
    let mut opencode_std = Vec::new();
    let mut opencode_go = Vec::new();
    let mut others = Vec::new();
    let mut seen = HashSet::new();

    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty()
            || trimmed.contains(' ')
            || !trimmed.contains('/')
            || trimmed.starts_with('>')
        {
            continue;
        }
        if !seen.insert(trimmed.to_string()) {
            continue;
        }
        if trimmed.starts_with("opencode/") {
            opencode_std.push(trimmed.to_string());
        } else if trimmed.starts_with("opencode-go/") {
            opencode_go.push(trimmed.to_string());
        } else {
            others.push(trimmed.to_string());
        }
    }

    // Keep opencode/big-pickle at the very top when present
    if let Some(pos) = opencode_std.iter().position(|m| m == "opencode/big-pickle") {
        let m = opencode_std.remove(pos);
        opencode_std.insert(0, m);
    }

    let mut combined = Vec::with_capacity(opencode_std.len() + opencode_go.len() + others.len());
    combined.extend(opencode_std);
    combined.extend(opencode_go);
    combined.extend(others);
    combined
}

#[async_trait]
impl AiProvider for OpenCodeProvider {
    fn name(&self) -> &'static str {
        "OpenCode"
    }

    async fn list_models(&self, opencode_token: Option<&str>) -> (Vec<String>, String) {
        if !self.simulate_mode && Self::detect_opencode_cli_at(&self.opencode_bin).await {
            let mut cmd = Command::new(&self.opencode_bin);
            cmd.args(["models", "--standalone"]);
            let tok = opencode_token.unwrap_or("").trim();
            Self::apply_opencode_env(&mut cmd, &self.opencode_home, tok);

            if let Ok(Ok(out)) = tokio::time::timeout(Duration::from_secs(10), cmd.output()).await {
                if out.status.success() {
                    let stdout = String::from_utf8_lossy(&out.stdout);
                    let mut parsed = parse_opencode_models_output(&stdout);
                    if !parsed.is_empty() {
                        if tok.is_empty() {
                            for preset in curated_fallback_models() {
                                if !parsed.contains(&preset) {
                                    parsed.push(preset);
                                }
                            }
                        }
                        return (parsed, "cli".to_string());
                    }
                }
            }
        }
        (curated_fallback_models(), "fallback".to_string())
    }

    async fn get_usage(&self, opencode_token: Option<&str>) -> OpenCodeUsageResponse {
        let fetched_at = Utc::now().to_rfc3339();
        if self.simulate_mode {
            return OpenCodeUsageResponse {
                quota_available: true,
                quota_source: "simulated".to_string(),
                quota_message: None,
                rolling_5h: Some(OpenCodeQuotaWindow {
                    status: "ok".to_string(),
                    used_percent: 24.0,
                    remaining_percent: 76.0,
                    resets_at: Some((Utc::now() + chrono::Duration::hours(3)).to_rfc3339()),
                }),
                weekly: Some(OpenCodeQuotaWindow {
                    status: "ok".to_string(),
                    used_percent: 18.0,
                    remaining_percent: 82.0,
                    resets_at: Some((Utc::now() + chrono::Duration::days(4)).to_rfc3339()),
                }),
                monthly: Some(OpenCodeQuotaWindow {
                    status: "ok".to_string(),
                    used_percent: 11.0,
                    remaining_percent: 89.0,
                    resets_at: Some((Utc::now() + chrono::Duration::days(19)).to_rfc3339()),
                }),
                local_stats: Some(OpenCodeLocalStats {
                    sessions: 12,
                    prompts: 48,
                    input_tokens: 420_000,
                    output_tokens: 68_500,
                    reasoning_tokens: 112_000,
                    cache_read_tokens: 1_850_000,
                    cost_usd: 1.42,
                }),
                fetched_at,
            };
        }

        let (remote, local_stats) = tokio::join!(
            self.fetch_remote_go_quota(opencode_token),
            self.fetch_local_cli_stats(opencode_token),
        );
        let (quota_available, quota_source, quota_message, rolling_5h, weekly, monthly) = remote;

        OpenCodeUsageResponse {
            quota_available,
            quota_source,
            quota_message,
            rolling_5h,
            weekly,
            monthly,
            local_stats,
            fetched_at,
        }
    }

    async fn test_connection(
        &self,
        opencode_token: Option<&str>,
        opencode_model: Option<&str>,
    ) -> AiConnectionTest {
        let start = Instant::now();
        let cli_detected = Self::detect_opencode_cli_at(&self.opencode_bin).await;
        let token = opencode_token.map(str::trim).unwrap_or("");
        let target_model = self.resolve_model(opencode_model);

        if token.is_empty() {
            return AiConnectionTest {
                ok: false,
                latency_ms: start.elapsed().as_millis() as u64,
                message: if cli_detected {
                    "OpenCode CLI detected, but no API token is configured.".to_string()
                } else {
                    "No OpenCode API token was provided.".to_string()
                },
                cli_detected,
                provider: AiProviderId::Opencode,
                transport: AiTransportMode::Cli,
            };
        }

        if token.len() < 6 {
            return AiConnectionTest {
                ok: false,
                latency_ms: start.elapsed().as_millis() as u64,
                message: "The OpenCode token looks too short.".to_string(),
                cli_detected,
                provider: AiProviderId::Opencode,
                transport: AiTransportMode::Cli,
            };
        }

        if self.simulate_mode {
            return AiConnectionTest {
                ok: true,
                latency_ms: start.elapsed().as_millis().max(12) as u64,
                message: if cli_detected {
                    format!("OpenCode CLI & token verified ({}, simulate mode).", target_model)
                } else {
                    format!("OpenCode token accepted ({}, simulate mode).", target_model)
                },
                cli_detected,
                provider: AiProviderId::Opencode,
                transport: AiTransportMode::Cli,
            };
        }

        if !cli_detected {
            return AiConnectionTest {
                ok: false,
                latency_ms: start.elapsed().as_millis() as u64,
                message: "The `opencode` binary is not installed on the server. Rebuild the updated Docker image.".to_string(),
                cli_detected: false,
                provider: AiProviderId::Opencode,
                transport: AiTransportMode::Cli,
            };
        }

        let mut test_logs = Vec::new();
        match self
            .run_opencode_text(
                "Reply with ONLY valid JSON: {\"ok\": true}",
                token,
                Some(&target_model),
                Some(FALLBACK_NONE),
                45,
                &mut test_logs,
            )
            .await
        {
            Ok(_) => AiConnectionTest {
                ok: true,
                latency_ms: start.elapsed().as_millis().max(15) as u64,
                message: format!(
                    "OpenCode CLI connected and working (model {}).",
                    target_model
                ),
                cli_detected: true,
                provider: AiProviderId::Opencode,
                transport: AiTransportMode::Cli,
            },
            Err(err) => AiConnectionTest {
                ok: false,
                latency_ms: start.elapsed().as_millis() as u64,
                message: format!("OpenCode CLI rejected model {}: {}", target_model, err),
                cli_detected: true,
                provider: AiProviderId::Opencode,
                transport: AiTransportMode::Cli,
            },
        }
    }

    async fn discover_project(
        &self,
        game: &Game,
        enabled_targets: &[TargetOs],
        opencode_token: Option<&str>,
        opencode_model: Option<&str>,
        opencode_fallback_model: Option<&str>,
        github_token: Option<&str>,
        simulate: bool,
        progress_tx: Option<mpsc::Sender<String>>,
    ) -> Result<DiscoveryResult, String> {
        let targets: Vec<TargetOs> = if enabled_targets.is_empty() {
            vec![TargetOs::Windows]
        } else {
            enabled_targets.to_vec()
        };

        let target_labels: Vec<&str> = targets.iter().map(|t| t.short_label()).collect();
        let mut logs = vec![JobLog::now(
            "info",
            format!(
                "[OpenCode] Starting per-platform {} search for {} (TitleID {}) across [{}]...",
                game.console_id.display_name(),
                game.title,
                game.title_id,
                target_labels.join(", ")
            ),
        )];

        if simulate {
            tokio::time::sleep(Duration::from_millis(250)).await;
            let slug = Game::slugify(&game.title);
            let now = Utc::now();
            let next_check = (now + chrono::Duration::days(7)).to_rfc3339();
            let repo_org = if game.console_id == ConsoleId::Switch2 {
                "ns2-static"
            } else {
                "nx-static"
            };
            let repo_name = format!("{}/{}-recomp", repo_org, slug);
            let repo_url = format!("https://github.com/{}", repo_name);
            let commit_hash = format!("{:07x}", (now.timestamp_millis() as u64) & 0x0fff_ffff);
            let version = game
                .repo
                .as_ref()
                .map(|r| r.version.clone())
                .unwrap_or_else(|| "v1.0.0".to_string());

            let shared_repo = GameRepoInfo {
                name: repo_name.clone(),
                url: repo_url.clone(),
                commit_hash: commit_hash.clone(),
                version: version.clone(),
                last_check_at: Some(now.to_rfc3339()),
                next_check_at: Some(next_check),
            };
            let shared_upstream = build_simulated_upstream_metadata(&repo_name, &repo_url, &game.title);

            let mut platform_repos = Vec::with_capacity(targets.len());
            for (idx, &target_os) in targets.iter().enumerate() {
                if let Some(ref tx) = progress_tx {
                    let _ = tx
                        .send(format!(
                            "Searching {} ({}/{})...",
                            target_os.display_name(),
                            idx + 1,
                            targets.len()
                        ))
                        .await;
                }
                let strategy = match target_os {
                    TargetOs::Windows => BuildStrategy {
                        deps: "Clang 19, CMake 3.30, Ninja, mingw-w64, SDL3, Vulkan SDK".to_string(),
                        command: format!(
                            "cmake -B build-win64 -G Ninja -DNX_STATIC_TARGET=win64 && ninja -C build-win64 {}_portable",
                            slug.replace('-', "_")
                        ),
                        packaging: format!(
                            "Portable .zip archive containing {}.exe and bundled runtime libraries.",
                            slug
                        ),
                    },
                    TargetOs::Linux => BuildStrategy {
                        deps: "Clang 19, CMake 3.30, Ninja, patchelf, SDL3, Vulkan SDK".to_string(),
                        command: format!(
                            "cmake -B build-linux -G Ninja && ninja -C build-linux {}_portable",
                            slug.replace('-', "_")
                        ),
                        packaging: format!(
                            "Portable Linux x86_64 .zip containing {}.sh, ELF binary, and bundled lib/.",
                            slug
                        ),
                    },
                    TargetOs::Steamdeck => BuildStrategy {
                        deps: "Clang 19, CMake 3.30, Ninja (Zen 2), patchelf, SDL3, RADV Vulkan".to_string(),
                        command: format!(
                            "cmake -B build-steamdeck -G Ninja && ninja -C build-steamdeck {}_portable",
                            slug.replace('-', "_")
                        ),
                        packaging: format!(
                            "Steam Deck portable .zip containing {}-SteamDeck.sh preconfigured for 1280x800 Vulkan.",
                            slug
                        ),
                    },
                    TargetOs::Macos => BuildStrategy {
                        deps: "Clang, CMake, Ninja, SDL3, MoltenVK".to_string(),
                        command: "cmake -B build-macos -G Ninja && ninja -C build-macos".to_string(),
                        packaging: format!("Portable macOS .zip bundle for {}.", slug),
                    },
                };
                platform_repos.push(PlatformRepoAssignment {
                    target_os,
                    status: PlatformRepoStatus::Found,
                    repo: Some(shared_repo.clone()),
                    strategy: Some(strategy),
                    selection_reason: Some(format!(
                        "Selected {} as the verified upstream static recompilation for {}.",
                        repo_name,
                        target_os.display_name()
                    )),
                    compatibility_note: None,
                    improvements: vec![
                        "Native 60 FPS unlocked frame pacing with AOT Vulkan shader pipeline."
                            .to_string(),
                        format!(
                            "Zero-install portable {} bundle with automatic controller mapping.",
                            target_os.display_name()
                        ),
                    ],
                    upstream: Some(shared_upstream.clone()),
                });
            }

            logs.push(JobLog::now(
                "info",
                format!(
                    "[GitHub] Matched static recompilation project {} @ {} across {} platform(s).",
                    repo_name,
                    commit_hash,
                    platform_repos.len()
                ),
            ));

            let primary_strategy = platform_repos.first().and_then(|p| p.strategy.clone());

            return Ok(DiscoveryResult {
                found: true,
                repo: Some(shared_repo),
                strategy: primary_strategy,
                platform_repos,
                improvements: vec![
                    "Native 60 FPS unlocked frame pacing with AOT Vulkan shader pipeline."
                        .to_string(),
                    "Zero-install portable bundle with automatic controller mapping.".to_string(),
                ],
                update_summary: None,
                logs,
            });
        }

        // 1. Fetch community Switch recomp catalog + shared GitHub candidate pool ONCE per game
        let (catalog_excerpt, catalog_repos) = self.fetch_awesome_catalog_context(game).await;
        if !catalog_repos.is_empty() {
            logs.push(JobLog::now(
                "info",
                format!(
                    "[Catalog] References found in awesome-switch-recomp: {}",
                    catalog_repos.join(", ")
                ),
            ));
        }

        let candidates = self
            .gather_candidates(game, &targets, &catalog_repos, github_token)
            .await;

        logs.push(JobLog::now(
            "info",
            format!(
                "[GitHub] Collected {} shared candidate(s) for per-platform OpenCode evaluation.",
                candidates.len()
            ),
        ));

        let now = Utc::now();
        let next_check = (now + chrono::Duration::days(7)).to_rfc3339();
        let has_token = opencode_token.map(str::trim).filter(|t| !t.is_empty());

        let mut platform_repos: Vec<PlatformRepoAssignment> = Vec::with_capacity(targets.len());
        let mut combined_improvements: Vec<String> = Vec::new();
        let mut seen_repo_urls: HashSet<String> = HashSet::new();

        // 2. Run an independent evaluation per enabled target platform
        for (idx, &target_os) in targets.iter().enumerate() {
            if let Some(ref tx) = progress_tx {
                let _ = tx
                    .send(format!(
                        "Searching {} ({}/{})...",
                        target_os.display_name(),
                        idx + 1,
                        targets.len()
                    ))
                    .await;
            }

            let mut evaluated_by_ai = false;
            let mut assignment: Option<PlatformRepoAssignment> = None;

            if let Some(tok) = has_token {
                match self
                    .evaluate_candidates_with_opencode_for_target(
                        game,
                        target_os,
                        &catalog_excerpt,
                        &candidates,
                        tok,
                        opencode_model,
                        opencode_fallback_model,
                        &mut logs,
                    )
                    .await
                {
                    Ok(mut decision) => {
                        evaluated_by_ai = true;
                        if decision.found {
                            if let (Some(repo_name), Some(repo_url)) =
                                (decision.repo_full_name.take(), decision.repo_url.take())
                            {
                                let matched_cand = candidates
                                    .iter()
                                    .find(|c| c.full_name.eq_ignore_ascii_case(&repo_name));
                                let commit_hash = decision
                                    .commit_hash
                                    .take()
                                    .filter(|s| !s.trim().is_empty())
                                    .or_else(|| matched_cand.map(|c| c.commit_sha.clone()))
                                    .unwrap_or_else(|| "main".to_string());
                                let version = decision
                                    .version
                                    .take()
                                    .filter(|s| !s.trim().is_empty())
                                    .or_else(|| matched_cand.and_then(|c| c.release_tag.clone()))
                                    .unwrap_or_else(|| "main".to_string());

                                logs.push(JobLog::now(
                                    "ok",
                                    format!(
                                        "[OpenCode/{}] Verified project: {} ({} @ {}).",
                                        target_os.short_label(),
                                        repo_name,
                                        version,
                                        commit_hash
                                    ),
                                ));

                                let mut improvements = std::mem::take(&mut decision.improvements);
                                let compat_note = decision
                                    .compatibility_note
                                    .take()
                                    .filter(|s| !s.trim().is_empty());
                                if let Some(ref warn) = compat_note {
                                    logs.push(JobLog::now(
                                        "warn",
                                        format!("[OpenCode/{}] {}", target_os.short_label(), warn),
                                    ));
                                }
                                if improvements.is_empty() {
                                    improvements.push(format!(
                                        "Static recompilation project verified by OpenCode for {}: {}.",
                                        target_os.display_name(),
                                        repo_name
                                    ));
                                }

                                let fallback_strat = matched_cand
                                    .map(|c| infer_strategy_for_candidate_and_target(c, target_os));
                                let strategy = BuildStrategy {
                                    deps: decision.deps.take().unwrap_or_else(|| {
                                        fallback_strat
                                            .as_ref()
                                            .map(|s| s.deps.clone())
                                            .unwrap_or_else(|| {
                                                format!(
                                                    "OpenCode Agent + {} toolchain",
                                                    target_os.display_name()
                                                )
                                            })
                                    }),
                                    command: decision
                                        .command
                                        .take()
                                        .filter(|s| !s.trim().is_empty())
                                        .unwrap_or_else(|| "opencode-agent".to_string()),
                                    packaging: decision.packaging.take().unwrap_or_else(|| {
                                        fallback_strat
                                            .map(|s| s.packaging)
                                            .unwrap_or_else(|| {
                                                format!(
                                                    "Portable {} package (.zip).",
                                                    target_os.display_name()
                                                )
                                            })
                                    }),
                                };

                                seen_repo_urls.insert(normalize_repo_identity(&repo_url));
                                for imp in &improvements {
                                    if !combined_improvements.contains(imp) {
                                        combined_improvements.push(imp.clone());
                                    }
                                }

                                assignment = Some(PlatformRepoAssignment {
                                    target_os,
                                    status: PlatformRepoStatus::Found,
                                    repo: Some(GameRepoInfo {
                                        name: repo_name,
                                        url: repo_url,
                                        commit_hash,
                                        version,
                                        last_check_at: Some(now.to_rfc3339()),
                                        next_check_at: Some(next_check.clone()),
                                    }),
                                    strategy: Some(strategy),
                                    selection_reason: decision
                                        .selection_reason
                                        .take()
                                        .filter(|s| !s.trim().is_empty()),
                                    compatibility_note: compat_note,
                                    improvements,
                                    upstream: None,
                                });
                            }
                        }

                        if assignment.is_none() {
                            logs.push(JobLog::now(
                                "info",
                                format!(
                                    "[OpenCode/{}] No compatible repository found for {} ({}).",
                                    target_os.short_label(),
                                    game.title,
                                    game.title_id
                                ),
                            ));
                            assignment = Some(PlatformRepoAssignment {
                                target_os,
                                status: PlatformRepoStatus::NoProjectFound,
                                repo: None,
                                strategy: None,
                                selection_reason: decision
                                    .selection_reason
                                    .take()
                                    .filter(|s| !s.trim().is_empty())
                                    .or_else(|| {
                                        Some(format!(
                                            "No compatible repository was found for {} among {} candidate(s).",
                                            target_os.display_name(),
                                            candidates.len()
                                        ))
                                    }),
                                compatibility_note: decision
                                    .compatibility_note
                                    .take()
                                    .filter(|s| !s.trim().is_empty()),
                                improvements: decision.improvements,
                                upstream: None,
                            });
                        }
                    }
                    Err(err) => {
                        logs.push(JobLog::now(
                            "warn",
                            format!(
                                "[OpenCode/{}] AI evaluation unavailable ({}); applying the deterministic filter.",
                                target_os.short_label(),
                                err
                            ),
                        ));
                    }
                }
            } else if idx == 0 {
                logs.push(JobLog::now(
                    "warn",
                    "[OpenCode] No API token configured; using the deterministic repository filter.",
                ));
            }

            if !evaluated_by_ai {
                if let Some(best) =
                    deterministic_pick_candidate_for_target(game, target_os, &candidates)
                {
                    let version = best
                        .release_tag
                        .clone()
                        .unwrap_or_else(|| best.default_branch.clone());
                    logs.push(JobLog::now(
                        "ok",
                        format!(
                            "[Discovery/{}] Compatible candidate found: {} ({} @ {}, {}).",
                            target_os.short_label(),
                            best.full_name,
                            version,
                            best.commit_sha,
                            best.language
                        ),
                    ));
                    let imp = if !best.description.trim().is_empty() {
                        best.description.clone()
                    } else {
                        format!("Repository found: {}.", best.full_name)
                    };
                    if !combined_improvements.contains(&imp) {
                        combined_improvements.push(imp.clone());
                    }
                    seen_repo_urls.insert(normalize_repo_identity(&best.html_url));
                    assignment = Some(PlatformRepoAssignment {
                        target_os,
                        status: PlatformRepoStatus::Found,
                        repo: Some(GameRepoInfo {
                            name: best.full_name.clone(),
                            url: best.html_url.clone(),
                            commit_hash: best.commit_sha.clone(),
                            version,
                            last_check_at: Some(now.to_rfc3339()),
                            next_check_at: Some(next_check.clone()),
                        }),
                        strategy: Some(infer_strategy_for_candidate_and_target(best, target_os)),
                        selection_reason: Some(format!(
                            "Selected {} for {} via deterministic repository match.",
                            best.full_name,
                            target_os.display_name()
                        )),
                        compatibility_note: None,
                        improvements: vec![imp],
                        upstream: None,
                    });
                } else {
                    assignment = Some(PlatformRepoAssignment {
                        target_os,
                        status: PlatformRepoStatus::NoProjectFound,
                        repo: None,
                        strategy: None,
                        selection_reason: Some(format!(
                            "No compatible public static recompilation repository was matched for {}.",
                            target_os.display_name()
                        )),
                        compatibility_note: None,
                        improvements: Vec::new(),
                        upstream: None,
                    });
                }
            }

            if let Some(entry) = assignment {
                platform_repos.push(entry);
            }
        }

        // 3. Pick deterministic primary repo/strategy for backward compatibility (Windows -> Linux -> SteamDeck -> macOS)
        let priority = [
            TargetOs::Windows,
            TargetOs::Linux,
            TargetOs::Steamdeck,
            TargetOs::Macos,
        ];
        let primary = priority
            .iter()
            .find_map(|os| {
                platform_repos
                    .iter()
                    .find(|p| p.target_os == *os && p.repo.is_some())
            })
            .or_else(|| platform_repos.iter().find(|p| p.repo.is_some()));

        if let Some(primary) = primary {
            let matched_count = platform_repos.iter().filter(|p| p.repo.is_some()).count();
            logs.push(JobLog::now(
                "info",
                format!(
                    "[Discovery] Matched {}/{} platform(s) across {} unique repository(ies).",
                    matched_count,
                    platform_repos.len(),
                    seen_repo_urls.len().max(1)
                ),
            ));
            return Ok(DiscoveryResult {
                found: true,
                repo: primary.repo.clone(),
                strategy: primary.strategy.clone(),
                platform_repos,
                improvements: combined_improvements,
                update_summary: None,
                logs,
            });
        }

        logs.push(JobLog::now(
            "info",
            format!(
                "[OpenCode] Scan completed for TitleID {}: 0 compatible projects across [{}].",
                game.title_id,
                target_labels.join(", ")
            ),
        ));
        Ok(DiscoveryResult {
            found: false,
            repo: None,
            strategy: None,
            platform_repos,
            improvements: vec![format!(
                "No public static recompilation project compatible with {} has been found yet. The server will check again automatically every week.",
                game.title
            )],
            update_summary: None,
            logs,
        })
    }

    async fn diagnose_error(
        &self,
        game: &Game,
        error_logs: &[JobLog],
        opencode_token: Option<&str>,
        opencode_model: Option<&str>,
        opencode_fallback_model: Option<&str>,
    ) -> DiagnosisResult {
        let mut logs = Vec::new();
        let tail: Vec<String> = error_logs
            .iter()
            .rev()
            .take(35)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .map(|l| format!("[{}] {} {}", l.level, l.ts, l.msg))
            .collect();

        if !self.simulate_mode {
            if let Some(tok) = opencode_token.filter(|t| !t.trim().is_empty()) {
                let prompt = format!(
                    "Explain in 2-3 clear English sentences why this static recompilation build failed for {} ({}) from repo {} and what the user should do. No markdown headings.\n\nLOGS:\n{}",
                    game.title,
                    game.title_id,
                    game.repo
                        .as_ref()
                        .map(|r| r.name.as_str())
                        .unwrap_or("unknown"),
                    tail.join("\n")
                );
                let fallback_setting = opencode_fallback_model.unwrap_or(FALLBACK_AUTO);
                if let Ok(reply) = self
                    .run_opencode_text(
                        &prompt,
                        tok,
                        opencode_model,
                        Some(fallback_setting),
                        120,
                        &mut logs,
                    )
                    .await
                {
                    let cleaned: String = reply
                        .lines()
                        .filter(|l| !l.trim_start().starts_with('>'))
                        .collect::<Vec<_>>()
                        .join(" ")
                        .trim()
                        .to_string();
                    if !cleaned.is_empty() {
                        return DiagnosisResult {
                            message: cleaned,
                            logs,
                        };
                    }
                }
            }
        }

        let last_err = error_logs
            .iter()
            .rev()
            .find(|l| l.level == "error" || l.level == "warn")
            .map(|l| l.msg.as_str())
            .unwrap_or("Unknown error during the build");

        let message = if game.has_build {
            format!(
                "The build stopped with: {}. The previous portable build is still intact and ready to download.",
                last_err
            )
        } else {
            format!(
                "The build could not be completed: {}. Check the technical logs and make sure the dump and the project are compatible.",
                last_err
            )
        };
        DiagnosisResult { message, logs }
    }

    async fn discover_project_with_config(
        &self,
        game: &Game,
        enabled_targets: &[TargetOs],
        cfg: &AiRuntimeConfig,
        github_token: Option<&str>,
        simulate: bool,
        progress_tx: Option<mpsc::Sender<String>>,
    ) -> Result<DiscoveryResult, String> {
        if cfg.provider == AiProviderId::Opencode && cfg.transport == AiTransportMode::Cli {
            return self
                .discover_project(
                    game,
                    enabled_targets,
                    cfg.api_key.as_deref(),
                    Some(&cfg.model),
                    Some(&cfg.opencode_fallback_model),
                    github_token,
                    simulate,
                    progress_tx,
                )
                .await;
        }
        if simulate {
            return self
                .discover_project(
                    game,
                    enabled_targets,
                    cfg.api_key.as_deref(),
                    Some(&cfg.model),
                    Some(&cfg.opencode_fallback_model),
                    github_token,
                    true,
                    progress_tx,
                )
                .await;
        }

        let targets: Vec<TargetOs> = if enabled_targets.is_empty() {
            vec![TargetOs::Windows]
        } else {
            enabled_targets.to_vec()
        };

        let mut logs = vec![JobLog::now(
            "info",
            format!(
                "[{} / {}] Starting search for {} (TitleID {})...",
                cfg.provider.display_name(),
                cfg.transport.as_str(),
                game.title,
                game.title_id
            ),
        )];
        let (catalog_excerpt, catalog_repos) = self.fetch_awesome_catalog_context(game).await;
        let candidates = self
            .gather_candidates(game, &targets, &catalog_repos, github_token)
            .await;

        let mut candidate_summary = String::new();
        for (idx, c) in candidates.iter().enumerate() {
            candidate_summary.push_str(&format!(
                "\n--- Candidate {} ---\nRepo: {}\nURL: {}\nLanguage: {} | Stars: {} | Commit: {} | Latest Release: {:?}\nDescription: {}\nREADME excerpt:\n{}\n",
                idx + 1,
                c.full_name,
                c.html_url,
                c.language,
                c.stars,
                c.commit_sha,
                c.release_tag,
                c.description,
                c.readme_excerpt.chars().take(900).collect::<String>(),
            ));
        }

        let prompt = format!(
            "You are Recompilerr's discovery analyst. Evaluate whether ANY candidate repository below is a GENUINE static recompilation or native PC port project specifically for {title} (TitleID: {title_id}).\n\
             CATALOG:\n{catalog}\n\
             CANDIDATES:\n{candidates}\n\
             Reply ONLY with a single raw JSON object:\n\
             {{\"found\":bool,\"repo_full_name\":string|null,\"repo_url\":string|null,\"version\":string|null,\"commit_hash\":string|null,\"deps\":string|null,\"command\":string|null,\"packaging\":string|null,\"compatibility_note\":string|null,\"improvements\":[string]}}",
            title = game.title,
            title_id = game.title_id,
            catalog = if catalog_excerpt.is_empty() { "(unavailable)" } else { &catalog_excerpt },
            candidates = if candidate_summary.is_empty() { "(none)" } else { &candidate_summary },
        );

        let registry = AiProviderRegistry::new(
            cfg.agent_home_dir.clone(),
            cfg.model.clone(),
            self.simulate_mode,
        );
        let now = Utc::now();
        let next_check = (now + chrono::Duration::days(7)).to_rfc3339();

        match registry.run_text_completion(cfg, &prompt, 120).await {
            Ok(raw) => {
                if let Some(decision) = extract_json_object(&raw)
                    .and_then(|s| serde_json::from_str::<AiTriageDecision>(s).ok())
                {
                    if decision.found {
                        if let (Some(repo_name), Some(repo_url)) =
                            (decision.repo_full_name, decision.repo_url)
                        {
                            let matched_cand = candidates
                                .iter()
                                .find(|c| c.full_name.eq_ignore_ascii_case(&repo_name));
                            let commit_hash = decision
                                .commit_hash
                                .filter(|s| !s.trim().is_empty())
                                .or_else(|| matched_cand.map(|c| c.commit_sha.clone()))
                                .unwrap_or_else(|| "main".to_string());
                            let version = decision
                                .version
                                .filter(|s| !s.trim().is_empty())
                                .or_else(|| matched_cand.and_then(|c| c.release_tag.clone()))
                                .unwrap_or_else(|| "main".to_string());
                            logs.push(JobLog::now(
                                "ok",
                                format!(
                                    "[{}] Verified project: {} ({} @ {}).",
                                    cfg.provider.display_name(),
                                    repo_name,
                                    version,
                                    commit_hash
                                ),
                            ));
                            let repo_info = GameRepoInfo {
                                name: repo_name,
                                url: repo_url,
                                commit_hash,
                                version,
                                last_check_at: Some(now.to_rfc3339()),
                                next_check_at: Some(next_check),
                            };
                            let strategy = BuildStrategy {
                                deps: decision
                                    .deps
                                    .unwrap_or_else(|| "AI Build Agent + cross-toolchain".to_string()),
                                command: decision
                                    .command
                                    .filter(|s| !s.trim().is_empty())
                                    .unwrap_or_else(|| "opencode-agent".to_string()),
                                packaging: decision
                                    .packaging
                                    .unwrap_or_else(|| "Portable package (.zip).".to_string()),
                            };
                            let platform_repos = targets
                                .iter()
                                .map(|&target_os| PlatformRepoAssignment {
                                    target_os,
                                    status: PlatformRepoStatus::Found,
                                    repo: Some(repo_info.clone()),
                                    strategy: Some(strategy.clone()),
                                    selection_reason: None,
                                    compatibility_note: decision.compatibility_note.clone(),
                                    improvements: decision.improvements.clone(),
                                    upstream: None,
                                })
                                .collect();
                            return Ok(DiscoveryResult {
                                found: true,
                                repo: Some(repo_info),
                                strategy: Some(strategy),
                                platform_repos,
                                improvements: decision.improvements,
                                update_summary: None,
                                logs,
                            });
                        }
                    }
                    return Ok(DiscoveryResult {
                        found: false,
                        repo: None,
                        strategy: None,
                        platform_repos: Vec::new(),
                        improvements: decision.improvements,
                        update_summary: None,
                        logs,
                    });
                }
            }
            Err(err) => {
                logs.push(JobLog::now(
                    "warn",
                    format!(
                        "[{}] AI evaluation unavailable ({}); applying deterministic filter.",
                        cfg.provider.display_name(),
                        err
                    ),
                ));
            }
        }

        let mut platform_repos = Vec::new();
        let mut primary_repo = None;
        let mut primary_strategy = None;
        let mut improvements = Vec::new();
        for &target_os in &targets {
            if let Some(best) = deterministic_pick_candidate_for_target(game, target_os, &candidates)
            {
                let version = best
                    .release_tag
                    .clone()
                    .unwrap_or_else(|| best.default_branch.clone());
                let repo_info = GameRepoInfo {
                    name: best.full_name.clone(),
                    url: best.html_url.clone(),
                    commit_hash: best.commit_sha.clone(),
                    version,
                    last_check_at: Some(now.to_rfc3339()),
                    next_check_at: Some(next_check.clone()),
                };
                let strategy = infer_strategy_for_candidate_and_target(best, target_os);
                if primary_repo.is_none() {
                    primary_repo = Some(repo_info.clone());
                    primary_strategy = Some(strategy.clone());
                    if !best.description.trim().is_empty() {
                        improvements.push(best.description.clone());
                    }
                }
                platform_repos.push(PlatformRepoAssignment {
                    target_os,
                    status: PlatformRepoStatus::Found,
                    repo: Some(repo_info),
                    strategy: Some(strategy),
                    selection_reason: None,
                    compatibility_note: None,
                    improvements: if best.description.trim().is_empty() {
                        Vec::new()
                    } else {
                        vec![best.description.clone()]
                    },
                    upstream: None,
                });
            } else {
                platform_repos.push(PlatformRepoAssignment {
                    target_os,
                    status: PlatformRepoStatus::NoProjectFound,
                    repo: None,
                    strategy: None,
                    selection_reason: None,
                    compatibility_note: None,
                    improvements: Vec::new(),
                    upstream: None,
                });
            }
        }

        if primary_repo.is_some() {
            return Ok(DiscoveryResult {
                found: true,
                repo: primary_repo,
                strategy: primary_strategy,
                platform_repos,
                improvements,
                update_summary: None,
                logs,
            });
        }

        Ok(DiscoveryResult {
            found: false,
            repo: None,
            strategy: None,
            platform_repos,
            improvements: vec![format!(
                "No compatible public static recompilation project for {} has been found yet.",
                game.title
            )],
            update_summary: None,
            logs,
        })
    }

    async fn diagnose_error_with_config(
        &self,
        game: &Game,
        error_logs: &[JobLog],
        cfg: &AiRuntimeConfig,
    ) -> DiagnosisResult {
        if cfg.provider == AiProviderId::Opencode && cfg.transport == AiTransportMode::Cli {
            return self
                .diagnose_error(
                    game,
                    error_logs,
                    cfg.api_key.as_deref(),
                    Some(&cfg.model),
                    Some(&cfg.opencode_fallback_model),
                )
                .await;
        }
        if !self.simulate_mode {
            let tail: Vec<String> = error_logs
                .iter()
                .rev()
                .take(35)
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .map(|l| format!("[{}] {} {}", l.level, l.ts, l.msg))
                .collect();
            let prompt = format!(
                "Explain in 2-3 clear English sentences why this static recompilation build failed for {} ({}) and what the user should do. No markdown headings.\n\nLOGS:\n{}",
                game.title,
                game.title_id,
                tail.join("\n")
            );
            let registry = AiProviderRegistry::new(
                cfg.agent_home_dir.clone(),
                cfg.model.clone(),
                self.simulate_mode,
            );
            if let Ok(reply) = registry.run_text_completion(cfg, &prompt, 90).await {
                let cleaned = reply.trim().to_string();
                if !cleaned.is_empty() {
                    return DiagnosisResult {
                        message: cleaned,
                        logs: Vec::new(),
                    };
                }
            }
        }
        self.diagnose_error(game, error_logs, None, None, None)
            .await
    }
}
