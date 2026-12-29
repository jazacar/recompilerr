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
use crate::data::model::game::{
    format_version_and_commit, is_real_commit_hash, normalize_repo_identity, sanitize_commit_hash,
    Game,
};
use crate::data::model::game_repo_info::GameRepoInfo;
use crate::data::model::job_log::JobLog;
use crate::data::model::opencode_local_stats::OpenCodeLocalStats;
use crate::data::model::opencode_quota_window::OpenCodeQuotaWindow;
use crate::data::model::opencode_usage_response::OpenCodeUsageResponse;
use crate::data::model::platform_repo_assignment::PlatformRepoAssignment;
use crate::data::model::platform_repo_status::PlatformRepoStatus;
use crate::data::model::project_candidate::ProjectCandidate;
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
use crate::engine::console::console_evidence::{console_evidence, ConsoleEvidence};
use crate::util::app_logger;
use crate::util::outside_text::{one_line, quoted, repo_description};
use crate::util::prompt_input::output_with_prompt;
use crate::util::terminal_text::command_text;

const DEFAULT_AWESOME_SWITCH_RECOMP_URL: &str =
    "https://raw.githubusercontent.com/AIshihzong/awesome-switch-recomp/main/README.md";
/// The CLI is a large binary. The first run after a start has to read more than 100 MB of it, which
/// can take several seconds on a slow or busy disk.
const CLI_DETECTION_TIMEOUT: Duration = Duration::from_secs(30);
const DEFAULT_GITHUB_API_BASE: &str = "https://api.github.com";
const DEFAULT_GITHUB_RAW_BASE: &str = "https://raw.githubusercontent.com";
const OPENCODE_GO_USAGE_URLS: [&str; 2] = [
    "https://opencode.ai/inference/go/v1/usage",
    "https://opencode.ai/zen/go/v1/usage",
];

/// Part of the community catalog that the AI gets. The catalog is a file of others without any limit
/// of its own, and a line is a row of its table: about 500 characters in the longest ones.
const MAX_CATALOG_LINES: usize = 80;
const MAX_CATALOG_LINE_CHARS: usize = 1000;

/// Limits of the other texts in a prompt, above what GitHub accepts for each one. With the ones of
/// the catalog and the number of candidates, they also limit the whole prompt.
const MAX_NAME_CHARS: usize = 200;
const MAX_URL_CHARS: usize = 300;
const MAX_TAG_OR_FILE_CHARS: usize = 255;
const MAX_SHORT_FIELD_CHARS: usize = 50;
const MAX_TOPICS: usize = 20;
const MAX_README_CHARS: usize = 1200;
/// The end of a build log for a diagnosis. A line of a command has at most 400 characters, but an
/// error can have the whole output of one.
const MAX_DIAGNOSIS_LINES: usize = 35;
const MAX_DIAGNOSIS_LINE_CHARS: usize = 2000;

pub struct OpenCodeProvider {
    http: Client,
    opencode_home: PathBuf,
    default_model: String,
    simulate_mode: bool,
    opencode_bin: String,
    github_api_base: String,
    github_raw_base: String,
    awesome_catalog_url: String,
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
            github_api_base: DEFAULT_GITHUB_API_BASE.to_string(),
            github_raw_base: DEFAULT_GITHUB_RAW_BASE.to_string(),
            awesome_catalog_url: DEFAULT_AWESOME_SWITCH_RECOMP_URL.to_string(),
        }
    }

    pub fn with_binary(mut self, bin: impl Into<String>) -> Self {
        self.opencode_bin = bin.into();
        self
    }

    pub fn with_github_endpoints(
        mut self,
        api_base: impl Into<String>,
        raw_base: impl Into<String>,
        catalog_url: impl Into<String>,
    ) -> Self {
        self.github_api_base = api_base.into().trim_end_matches('/').to_string();
        self.github_raw_base = raw_base.into().trim_end_matches('/').to_string();
        self.awesome_catalog_url = catalog_url.into();
        self
    }

    pub async fn detect_opencode_cli() -> bool {
        Self::detect_opencode_cli_at("opencode").await
    }

    /// A missing binary is known at once. One that does not answer in `CLI_DETECTION_TIMEOUT` counts
    /// as missing, with a warning in the server log.
    pub async fn detect_opencode_cli_at(bin: &str) -> bool {
        let mut cmd = Command::new(bin);
        cmd.arg("--version").kill_on_drop(true);
        match tokio::time::timeout(CLI_DETECTION_TIMEOUT, cmd.output()).await {
            Ok(Ok(out)) => out.status.success(),
            Ok(Err(_)) => false,
            Err(_) => {
                app_logger::warn(
                    "OpenCodeProvider::detect_opencode_cli_at",
                    &format!(
                        "`{} --version` did not answer in {} s; it is treated as not installed",
                        bin,
                        CLI_DETECTION_TIMEOUT.as_secs()
                    ),
                );
                false
            }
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
            cmd.args(["run", "--standalone", "--auto", "--model", model]);
            cmd.kill_on_drop(true);
            Self::apply_opencode_env(&mut cmd, opencode_home, token);

            let output = output_with_prompt(&mut cmd, prompt);
            let err_detail =
                match tokio::time::timeout(Duration::from_secs(timeout_secs), output).await {
                    Ok(Ok(out)) if out.status.success() => {
                        let stdout = command_text(&out.stdout);
                        if !stdout.is_empty() {
                            return Ok(stdout);
                        }
                        format!("OpenCode model {} returned empty output", model)
                    }
                    Ok(Ok(out)) => {
                        let stderr = command_text(&out.stderr);
                        let stdout = command_text(&out.stdout);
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
        let stdout = command_text(&out.stdout);
        parse_opencode_stats_json(&stdout)
    }

    /// Sets `incomplete` if a failure may have hidden projects.
    async fn fetch_awesome_catalog_context(
        &self,
        game: &Game,
        incomplete: &mut bool,
    ) -> (String, Vec<String>) {
        let resp = match self.http.get(&self.awesome_catalog_url).send().await {
            Ok(r) if r.status().is_success() => r,
            other => {
                *incomplete |= other.map_or(true, |r| !is_definitive_miss(r.status()));
                return (String::new(), Vec::new());
            }
        };
        let Ok(body) = resp.text().await else {
            *incomplete = true;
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
                if matched_lines.len() < MAX_CATALOG_LINES {
                    matched_lines.push(one_line(line, MAX_CATALOG_LINE_CHARS));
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
        logs: &mut Vec<JobLog>,
        incomplete: &mut bool,
    ) -> Option<CandidateDossier> {
        let mut req = self
            .http
            .get(format!("{}/repos/{}", self.github_api_base, full_name));
        if let Some(tok) = github_token.filter(|t| !t.trim().is_empty()) {
            req = req.bearer_auth(tok.trim());
        }
        let resp = match req.send().await {
            Ok(r) => r,
            Err(e) => {
                let msg = format_github_network_error(
                    &format!("GitHub repo lookup failed for {}", full_name),
                    &e,
                );
                *incomplete = true;
                app_logger::warn("OpenCodeProvider::fetch_repo_dossier", &msg);
                logs.push(JobLog::now("warn", format!("[GitHub] {}", msg)));
                return None;
            }
        };
        if !resp.status().is_success() {
            *incomplete |= !is_definitive_miss(resp.status());
            let msg = format_github_response_error(
                &format!("GitHub repo lookup failed for {}", full_name),
                &resp,
            );
            app_logger::warn("OpenCodeProvider::fetch_repo_dossier", &msg);
            logs.push(JobLog::now("warn", format!("[GitHub] {}", msg)));
            return None;
        }
        let repo = match resp.json::<GithubRepoItem>().await {
            Ok(r) => r,
            Err(e) => {
                let msg = format!(
                    "GitHub repo lookup returned invalid JSON for {}: {}",
                    full_name, e
                );
                *incomplete = true;
                app_logger::warn("OpenCodeProvider::fetch_repo_dossier", &msg);
                logs.push(JobLog::now("warn", format!("[GitHub] {}", msg)));
                return None;
            }
        };
        Some(self.enrich_candidate(repo, github_token, logs, incomplete).await)
    }

    async fn enrich_candidate(
        &self,
        repo: GithubRepoItem,
        github_token: Option<&str>,
        logs: &mut Vec<JobLog>,
        incomplete: &mut bool,
    ) -> CandidateDossier {
        let branch = repo
            .default_branch
            .clone()
            .unwrap_or_else(|| "main".to_string());

        // Fetch latest release (tag + Windows asset hints)
        let mut release_tag = None;
        let mut release_assets = Vec::new();
        let mut rel_req = self.http.get(format!(
            "{}/repos/{}/releases/latest",
            self.github_api_base, repo.full_name
        ));
        if let Some(tok) = github_token.filter(|t| !t.trim().is_empty()) {
            rel_req = rel_req.bearer_auth(tok.trim());
        }
        match rel_req.send().await {
            Ok(resp) if resp.status().is_success() => {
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
            Ok(resp) if resp.status().as_u16() == 404 => {}
            Ok(resp) => {
                let msg = format_github_response_error(
                    &format!("GitHub latest release lookup failed for {}", repo.full_name),
                    &resp,
                );
                app_logger::warn("OpenCodeProvider::enrich_candidate", &msg);
                logs.push(JobLog::now("warn", format!("[GitHub] {}", msg)));
            }
            Err(e) => {
                let msg = format_github_network_error(
                    &format!("GitHub latest release lookup failed for {}", repo.full_name),
                    &e,
                );
                app_logger::warn("OpenCodeProvider::enrich_candidate", &msg);
                logs.push(JobLog::now("warn", format!("[GitHub] {}", msg)));
            }
        }

        // Fetch latest commit SHA on default branch (never fall back to pushed_at date or branch name)
        let mut commit_sha = String::new();
        let mut commit_req = self.http.get(format!(
            "{}/repos/{}/commits/{}",
            self.github_api_base, repo.full_name, branch
        ));
        if let Some(tok) = github_token.filter(|t| !t.trim().is_empty()) {
            commit_req = commit_req.bearer_auth(tok.trim());
        }
        match commit_req.send().await {
            Ok(resp) if resp.status().is_success() => match resp.json::<GithubCommit>().await {
                Ok(c) => {
                    let sha = c.sha.trim();
                    if is_real_commit_hash(sha) {
                        commit_sha = sha[..7].to_string();
                    } else {
                        let msg = format!(
                            "GitHub commit lookup for {}@{} returned invalid SHA '{}'",
                            repo.full_name, branch, c.sha
                        );
                        app_logger::warn("OpenCodeProvider::enrich_candidate", &msg);
                        logs.push(JobLog::now("warn", format!("[GitHub] {}", msg)));
                    }
                }
                Err(e) => {
                    let msg = format!(
                        "GitHub commit lookup for {}@{} returned invalid JSON: {}",
                        repo.full_name, branch, e
                    );
                    app_logger::warn("OpenCodeProvider::enrich_candidate", &msg);
                    logs.push(JobLog::now("warn", format!("[GitHub] {}", msg)));
                }
            },
            Ok(resp) => {
                let msg = format_github_response_error(
                    &format!(
                        "GitHub commit lookup failed for {}@{}",
                        repo.full_name, branch
                    ),
                    &resp,
                );
                app_logger::warn("OpenCodeProvider::enrich_candidate", &msg);
                logs.push(JobLog::now("warn", format!("[GitHub] {}", msg)));
            }
            Err(e) => {
                let msg = format_github_network_error(
                    &format!(
                        "GitHub commit lookup failed for {}@{}",
                        repo.full_name, branch
                    ),
                    &e,
                );
                app_logger::warn("OpenCodeProvider::enrich_candidate", &msg);
                logs.push(JobLog::now("warn", format!("[GitHub] {}", msg)));
            }
        }

        // Fetch README excerpt from raw GitHub
        let readme_url = format!(
            "{}/{}/{}/README.md",
            self.github_raw_base, repo.full_name, branch
        );
        let readme_excerpt = match self.http.get(&readme_url).send().await {
            Ok(r) if r.status().is_success() => r
                .text()
                .await
                .unwrap_or_default()
                .chars()
                .take(1800)
                .collect::<String>(),
            other => {
                // The README can be what tells that the project is for this game
                *incomplete |= other.map_or(true, |r| !is_definitive_miss(r.status()));
                String::new()
            }
        };

        CandidateDossier {
            full_name: repo.full_name,
            html_url: repo.html_url,
            description: repo.description.unwrap_or_default(),
            topics: repo.topics,
            language: repo.language.unwrap_or_else(|| "Unknown".to_string()),
            stars: repo.stargazers_count.unwrap_or(0),
            default_branch: branch,
            pushed_at: repo.pushed_at,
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
        logs: &mut Vec<JobLog>,
        incomplete: &mut bool,
    ) -> Vec<CandidateDossier> {
        let mut by_name: HashMap<String, GithubRepoItem> = HashMap::new();
        let queries = build_search_queries_for_targets(game, enabled_targets);

        for q in queries {
            let mut req = self
                .http
                .get(format!("{}/search/repositories", self.github_api_base))
                .query(&[("q", q.as_str()), ("sort", "stars"), ("per_page", "5")]);

            if let Some(tok) = github_token.filter(|t| !t.trim().is_empty()) {
                req = req.bearer_auth(tok.trim());
            }

            let resp = match req.send().await {
                Ok(r) => r,
                Err(e) => {
                    *incomplete = true;
                    let msg = format_github_network_error("GitHub API unreachable", &e);
                    app_logger::warn("OpenCodeProvider::gather_candidates", &msg);
                    logs.push(JobLog::now("warn", format!("[GitHub] {}", msg)));
                    break;
                }
            };

            if !resp.status().is_success() {
                // A search without results is a 200, so any error hides them
                *incomplete = true;
                let msg = format_github_response_error(
                    &format!("GitHub search failed for query '{}'", q),
                    &resp,
                );
                app_logger::warn("OpenCodeProvider::gather_candidates", &msg);
                logs.push(JobLog::now("warn", format!("[GitHub] {}", msg)));
                if resp.status().as_u16() == 403 {
                    break;
                }
                continue;
            }

            let parsed = resp.json::<GithubSearchResponse>().await;
            *incomplete |= parsed.as_ref().map_or(true, |p| p.incomplete_results);
            if let Ok(parsed) = parsed {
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
                    dossiers.push(self.enrich_candidate(existing, github_token, logs, incomplete).await);
                } else if let Some(d) = self
                    .fetch_repo_dossier(slug, github_token, logs, incomplete)
                    .await
                {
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
                dossiers.push(self.enrich_candidate(item, github_token, logs, incomplete).await);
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
    ) -> Result<ParsedTriageDecision, String> {
        let prompt =
            build_candidate_evaluation_prompt_for_target(game, target_os, catalog_excerpt, candidates);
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
        parse_ai_triage_decision(&raw)
    }

    async fn evaluate_candidates_with_registry_for_target(
        &self,
        game: &Game,
        target_os: TargetOs,
        catalog_excerpt: &str,
        candidates: &[CandidateDossier],
        cfg: &AiRuntimeConfig,
        registry: &AiProviderRegistry,
    ) -> Result<ParsedTriageDecision, String> {
        let prompt =
            build_candidate_evaluation_prompt_for_target(game, target_os, catalog_excerpt, candidates);
        let raw = registry.run_text_completion(cfg, &prompt, 120).await?;
        parse_ai_triage_decision(&raw)
    }

    #[allow(clippy::too_many_arguments)]
    async fn discover_project_internal(
        &self,
        game: &Game,
        enabled_targets: &[TargetOs],
        provider_label: &str,
        opencode_cli: Option<(&str, Option<&str>, Option<&str>)>,
        multi_provider: Option<(&AiRuntimeConfig, &AiProviderRegistry)>,
        github_token: Option<&str>,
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
                "[{}] Starting per-platform {} search for {} (TitleID {}) across [{}]...",
                provider_label,
                game.console_id.display_name(),
                game.title,
                game.title_id,
                target_labels.join(", ")
            ),
        )];

        // 1. Fetch community Switch recomp catalog + shared GitHub candidate pool ONCE per game
        let mut incomplete = false;
        let (catalog_excerpt, catalog_repos) =
            self.fetch_awesome_catalog_context(game, &mut incomplete).await;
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
            .gather_candidates(
                game,
                &targets,
                &catalog_repos,
                github_token,
                &mut logs,
                &mut incomplete,
            )
            .await;

        logs.push(JobLog::now(
            "info",
            format!(
                "[GitHub] Collected {} shared candidate(s) for per-platform {} evaluation.",
                candidates.len(),
                provider_label
            ),
        ));

        let now = Utc::now();
        let next_check = (now + chrono::Duration::days(7)).to_rfc3339();
        let has_ai = opencode_cli.is_some() || multi_provider.is_some();

        let mut platform_repos: Vec<PlatformRepoAssignment> = Vec::with_capacity(targets.len());
        let mut combined_improvements: Vec<String> = Vec::new();
        let mut seen_repo_urls: HashSet<String> = HashSet::new();
        let mut all_candidates_map: HashMap<String, (ProjectCandidate, CandidateMeta)> =
            HashMap::new();
        let mut global_order: usize = 0;

        let mut record_candidate = |cand: &ProjectCandidate, meta: &CandidateMeta| {
            let key = ProjectCandidate::normalize_url(&cand.repo.url);
            if key.is_empty() {
                return;
            }
            match all_candidates_map.get_mut(&key) {
                Some((existing_cand, existing_meta)) => {
                    // Prefer feasible version if a repo is feasible on at least one enabled target.
                    let becomes_feasible = cand.feasible && !existing_cand.feasible;
                    existing_cand.merge_verdicts_from(cand);
                    existing_meta.unsure_console &= meta.unsure_console;
                    if becomes_feasible {
                        existing_meta.stars = existing_meta.stars.max(meta.stars);
                        existing_meta.has_release |= meta.has_release;
                    }
                }
                None => {
                    let mut tracked_meta = meta.clone();
                    tracked_meta.original_order = global_order;
                    global_order += 1;
                    all_candidates_map.insert(key, (cand.clone(), tracked_meta));
                }
            }
        };

        // 2. Ask the AI about every enabled target platform first: what it says about a project that
        // does not depend on the platform also helps the ones for which it does not answer
        let mut ai_results: Vec<Result<ParsedTriageDecision, String>> = Vec::new();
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

            if has_ai {
                let ai_result = if let Some((cfg, registry)) = multi_provider {
                    self.evaluate_candidates_with_registry_for_target(
                        game,
                        target_os,
                        &catalog_excerpt,
                        &candidates,
                        cfg,
                        registry,
                    )
                    .await
                } else if let Some((tok, model, fallback)) = opencode_cli {
                    self.evaluate_candidates_with_opencode_for_target(
                        game,
                        target_os,
                        &catalog_excerpt,
                        &candidates,
                        tok,
                        model,
                        fallback,
                        &mut logs,
                    )
                    .await
                } else {
                    Err("AI provider unavailable".to_string())
                };
                ai_results.push(ai_result);
            }
        }
        let siblings = SiblingEvaluations::new(ai_results.iter().flatten(), &candidates);

        // 3. Run an independent feasibility + ranking evaluation per enabled target platform
        let mut ai_results = ai_results.into_iter();
        for (idx, &target_os) in targets.iter().enumerate() {
            let mut evaluated_by_ai = false;
            let mut assignment: Option<PlatformRepoAssignment> = None;

            if let Some(ai_result) = ai_results.next() {
                match ai_result {
                    Ok(decision) => {
                        evaluated_by_ai = true;
                        let mut to_rank = Vec::new();
                        let mut extra_notes: HashMap<String, CandidateNotes> = HashMap::new();

                        for (cand_idx, ai_cand) in decision.candidates.into_iter().enumerate() {
                            let Some(repo_name) = ai_cand.repo_full_name else {
                                continue;
                            };
                            let Some(repo_url) = ai_cand.repo_url else {
                                continue;
                            };
                            let norm_url = ProjectCandidate::normalize_url(&repo_url);
                            let matched_cand = candidates.iter().find(|c| {
                                c.full_name.eq_ignore_ascii_case(&repo_name)
                                    || ProjectCandidate::normalize_url(&c.html_url) == norm_url
                            });
                            let commit_hash = ai_cand
                                .commit_hash
                                .as_deref()
                                .map(sanitize_commit_hash)
                                .filter(|s| !s.is_empty())
                                .or_else(|| {
                                    matched_cand
                                        .map(|c| sanitize_commit_hash(&c.commit_sha))
                                        .filter(|s| !s.is_empty())
                                })
                                .unwrap_or_default();
                            let version = ai_cand
                                .version
                                .filter(|s| !s.trim().is_empty())
                                .or_else(|| matched_cand.and_then(|c| c.release_tag.clone()))
                                .unwrap_or_else(|| "main".to_string());

                            let repo_info = GameRepoInfo {
                                name: repo_name,
                                url: repo_url,
                                commit_hash,
                                version,
                                last_check_at: Some(now.to_rfc3339()),
                                next_check_at: Some(next_check.clone()),
                            };
                            let fallback_strat = matched_cand
                                .map(|c| infer_strategy_for_candidate_and_target(c, target_os));
                            let strategy = BuildStrategy {
                                deps: ai_cand.deps.unwrap_or_else(|| {
                                    fallback_strat
                                        .as_ref()
                                        .map(|s| s.deps.clone())
                                        .unwrap_or_else(|| {
                                            format!(
                                                "{} Agent + {} toolchain",
                                                provider_label,
                                                target_os.display_name()
                                            )
                                        })
                                }),
                                command: ai_cand
                                    .command
                                    .filter(|s| !s.trim().is_empty())
                                    .unwrap_or_else(|| "opencode-agent".to_string()),
                                packaging: ai_cand.packaging.unwrap_or_else(|| {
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

                            let (feasible, feasibility_reason) = assess_candidate_feasibility(
                                &repo_info,
                                Some(&strategy),
                                ai_cand.feasible,
                                ai_cand.feasibility_reason.as_deref(),
                            );
                            let releases_url = ai_cand
                                .releases_url
                                .map(|s| s.trim().to_string())
                                .filter(|s| !s.is_empty())
                                .or_else(|| ProjectCandidate::default_releases_url(&repo_info.url));

                            extra_notes.insert(
                                norm_url,
                                CandidateNotes {
                                    improvements: ai_cand.improvements,
                                    compatibility_note: ai_cand.compatibility_note,
                                    selection_reason: ai_cand.selection_reason,
                                },
                            );

                            let meta = CandidateMeta {
                                stars: matched_cand.map(|c| c.stars).unwrap_or(0),
                                has_release: matched_cand.is_some_and(|c| c.release_tag.is_some()),
                                pushed_at: matched_cand.and_then(|c| c.pushed_at.clone()),
                                unsure_console: false,
                                original_order: cand_idx,
                            };
                            let mut proj_cand = ProjectCandidate {
                                repo: repo_info,
                                strategy: Some(strategy),
                                feasible,
                                feasibility_reason,
                                feasibility_source: Some(
                                    ProjectCandidate::FEASIBILITY_SOURCE_AI.to_string(),
                                ),
                                releases_url,
                                discarded_reason: None,
                                platform_verdicts: Vec::new(),
                            }
                            .evaluated_for(target_os);
                            // The verdict of the AI is new, but a commit that was already blocked
                            // for this platform ranks below the projects not tried yet.
                            if let Some(prev) = game
                                .candidates
                                .iter()
                                .find(|p| p.matches_url(&proj_cand.repo.url))
                            {
                                proj_cand.carry_forward_from(prev);
                            }
                            record_candidate(&proj_cand, &meta);
                            to_rank.push((proj_cand, meta));
                        }

                        let ranked = rank_candidates(to_rank);
                        for (r_idx, cand) in ranked.iter().enumerate() {
                            let status_tag = if cand.feasible {
                                "feasible"
                            } else {
                                "not buildable in container"
                            };
                            let detail = cand
                                .feasibility_reason
                                .as_deref()
                                .map(|r| format!(" — {}", r))
                                .unwrap_or_default();
                            logs.push(JobLog::now(
                                if cand.feasible { "info" } else { "warn" },
                                format!(
                                    "[{}/{}] Candidate #{}: {} ({}) [{}]{}",
                                    provider_label,
                                    target_os.short_label(),
                                    r_idx + 1,
                                    cand.repo.name,
                                    format_version_and_commit(
                                        &cand.repo.version,
                                        &cand.repo.commit_hash
                                    ),
                                    status_tag,
                                    detail
                                ),
                            ));
                        }

                        if let Some(selected) = ranked.first() {
                            let selected_key = ProjectCandidate::normalize_url(&selected.repo.url);
                            let notes = extra_notes.remove(&selected_key).unwrap_or_default();
                            let mut improvements = notes.improvements;
                            let compat_note = notes.compatibility_note;
                            let selection_reason = notes.selection_reason;
                            if improvements.is_empty() {
                                improvements = decision.improvements.clone();
                            }
                            let compat_note = compat_note.filter(|s| !s.trim().is_empty());
                            let selection_reason = selection_reason
                                .or_else(|| decision.selection_reason.clone())
                                .filter(|s| !s.trim().is_empty());

                            if selected.feasible {
                                logs.push(JobLog::now(
                                    "ok",
                                    format!(
                                        "[{}/{}] Selected buildable project: {} ({}).",
                                        provider_label,
                                        target_os.short_label(),
                                        selected.repo.name,
                                        format_version_and_commit(
                                            &selected.repo.version,
                                            &selected.repo.commit_hash
                                        )
                                    ),
                                ));
                                if let Some(ref warn) = compat_note {
                                    logs.push(JobLog::now(
                                        "warn",
                                        format!(
                                            "[{}/{}] {}",
                                            provider_label,
                                            target_os.short_label(),
                                            warn
                                        ),
                                    ));
                                }
                                if improvements.is_empty() {
                                    improvements.push(format!(
                                        "Static recompilation project verified for {}: {}.",
                                        target_os.display_name(),
                                        selected.repo.name
                                    ));
                                }
                                seen_repo_urls.insert(normalize_repo_identity(&selected.repo.url));
                                for imp in &improvements {
                                    if !combined_improvements.contains(imp) {
                                        combined_improvements.push(imp.clone());
                                    }
                                }
                                assignment = Some(PlatformRepoAssignment {
                                    target_os,
                                    status: PlatformRepoStatus::Found,
                                    repo: Some(selected.repo.clone()),
                                    strategy: selected.strategy.clone(),
                                    selection_reason,
                                    compatibility_note: compat_note,
                                    improvements,
                                    upstream: None,
                                    search_pending: false,
                                });
                            } else {
                                assignment = Some(PlatformRepoAssignment {
                                    target_os,
                                    status: PlatformRepoStatus::NoProjectFound,
                                    repo: None,
                                    strategy: None,
                                    selection_reason: selected
                                        .feasibility_reason
                                        .clone()
                                        .or(selection_reason),
                                    compatibility_note: compat_note,
                                    improvements,
                                    upstream: None,
                                    search_pending: false,
                                });
                            }
                        } else {
                            logs.push(JobLog::now(
                                "info",
                                format!(
                                    "[{}/{}] No compatible repository found for {} ({}).",
                                    provider_label,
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
                                    .filter(|s| !s.trim().is_empty())
                                    .or_else(|| {
                                        Some(format!(
                                            "No compatible repository was found for {} among {} candidate(s).",
                                            target_os.display_name(),
                                            candidates.len()
                                        ))
                                    }),
                                compatibility_note: None,
                                improvements: decision.improvements,
                                upstream: None,
                                search_pending: false,
                            });
                        }
                    }
                    Err(err) => {
                        incomplete = true;
                        logs.push(JobLog::now(
                            "warn",
                            format!(
                                "[{}/{}] AI evaluation unavailable ({}); applying the deterministic filter.",
                                provider_label,
                                target_os.short_label(),
                                err
                            ),
                        ));
                    }
                }
            } else if idx == 0 {
                logs.push(JobLog::now(
                    "warn",
                    format!(
                        "[{}] No API token configured; using the deterministic repository filter.",
                        provider_label
                    ),
                ));
            }

            if !evaluated_by_ai {
                let (matching, skipped) = deterministic_matching_candidates_for_target(
                    game,
                    target_os,
                    &candidates,
                    &catalog_repos,
                    &siblings,
                );
                for note in skipped {
                    let platform = target_os.short_label();
                    logs.push(JobLog::now("info", format!("[Discovery/{}] {}", platform, note)));
                }
                if !matching.is_empty() {
                    let mut descriptions: HashMap<String, String> = HashMap::new();
                    let mut unsure_urls: HashSet<String> = HashSet::new();
                    let mut to_rank = Vec::new();
                    for (cand_idx, (cand, unsure_console)) in matching.into_iter().enumerate() {
                        let version = cand
                            .release_tag
                            .clone()
                            .unwrap_or_else(|| cand.default_branch.clone());
                        let repo_info = GameRepoInfo {
                            name: cand.full_name.clone(),
                            url: cand.html_url.clone(),
                            commit_hash: sanitize_commit_hash(&cand.commit_sha),
                            version,
                            last_check_at: Some(now.to_rfc3339()),
                            next_check_at: Some(next_check.clone()),
                        };
                        let strategy = infer_strategy_for_candidate_and_target(cand, target_os);
                        let (readme_feasible, readme_reason) =
                            assess_readme_feasibility(&cand.readme_excerpt, &cand.description);
                        if unsure_console {
                            unsure_urls.insert(ProjectCandidate::normalize_url(&cand.html_url));
                        }
                        let (feasible, feasibility_reason) = assess_candidate_feasibility(
                            &repo_info,
                            Some(&strategy),
                            Some(readme_feasible),
                            readme_reason.as_deref(),
                        );
                        descriptions.insert(
                            ProjectCandidate::normalize_url(&cand.html_url),
                            repo_description(&cand.description),
                        );
                        let releases_url = ProjectCandidate::default_releases_url(&repo_info.url);
                        let meta = CandidateMeta {
                            stars: cand.stars,
                            has_release: cand.release_tag.is_some(),
                            pushed_at: cand.pushed_at.clone(),
                            unsure_console,
                            original_order: cand_idx,
                        };
                        let mut proj_cand = ProjectCandidate {
                            repo: repo_info,
                            strategy: Some(strategy),
                            feasible,
                            feasibility_reason,
                            feasibility_source: Some(
                                ProjectCandidate::FEASIBILITY_SOURCE_DETERMINISTIC.to_string(),
                            ),
                            releases_url,
                            discarded_reason: None,
                            platform_verdicts: Vec::new(),
                        }
                        .evaluated_for(target_os);
                        // Carry forward prior AI infeasibility verdicts and same-commit discard
                        // reasons before recording and ranking so infeasible repos are not re-picked.
                        if let Some(prev) = game
                            .candidates
                            .iter()
                            .find(|p| p.matches_url(&proj_cand.repo.url))
                        {
                            proj_cand.carry_forward_from(prev);
                        }
                        record_candidate(&proj_cand, &meta);
                        to_rank.push((proj_cand, meta));
                    }

                    let ranked = rank_candidates(to_rank);
                    if let Some(best) = ranked.first() {
                        let desc = descriptions
                            .get(&ProjectCandidate::normalize_url(&best.repo.url))
                            .cloned()
                            .unwrap_or_default();
                        if best.feasible {
                            logs.push(JobLog::now(
                                "ok",
                                format!(
                                    "[Discovery/{}] Compatible candidate selected: {} ({}).",
                                    target_os.short_label(),
                                    best.repo.name,
                                    format_version_and_commit(
                                        &best.repo.version,
                                        &best.repo.commit_hash
                                    )
                                ),
                            ));
                            let is_unsure = unsure_urls
                                .contains(&ProjectCandidate::normalize_url(&best.repo.url));
                            let compatibility_note = is_unsure.then(|| {
                                format!(
                                    "The texts of {} do not make clear that it is for {}. It was chosen because no better project was found.",
                                    best.repo.name,
                                    game.console_id.display_name()
                                )
                            });
                            if let Some(note) = &compatibility_note {
                                logs.push(JobLog::now(
                                    "warn",
                                    format!("[Discovery/{}] {}", target_os.short_label(), note),
                                ));
                            }
                            let imp = if !desc.trim().is_empty() {
                                desc
                            } else {
                                format!("Repository found: {}.", best.repo.name)
                            };
                            if !combined_improvements.contains(&imp) {
                                combined_improvements.push(imp.clone());
                            }
                            seen_repo_urls.insert(normalize_repo_identity(&best.repo.url));
                            assignment = Some(PlatformRepoAssignment {
                                target_os,
                                status: PlatformRepoStatus::Found,
                                repo: Some(best.repo.clone()),
                                strategy: best.strategy.clone(),
                                selection_reason: Some(format!(
                                    "Selected {} for {} via deterministic repository match.",
                                    best.repo.name,
                                    target_os.display_name()
                                )),
                                compatibility_note,
                                improvements: vec![imp],
                                upstream: None,
                                search_pending: false,
                            });
                        } else {
                            assignment = Some(PlatformRepoAssignment {
                                target_os,
                                status: PlatformRepoStatus::NoProjectFound,
                                repo: None,
                                strategy: None,
                                selection_reason: best.feasibility_reason.clone(),
                                compatibility_note: None,
                                improvements: Vec::new(),
                                upstream: None,
                                search_pending: false,
                            });
                        }
                    }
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
                        search_pending: false,
                    });
                }
            }

            if let Some(entry) = assignment {
                platform_repos.push(entry);
            }
        }

        // 4. Rank merged candidates across targets (feasible first) and pick primary repo
        let mut ranked_candidates =
            rank_candidates(all_candidates_map.into_values().collect());
        for candidate in &mut ranked_candidates {
            candidate.mark_unlisted_platforms(&targets);
        }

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
            if let Some(primary_repo) = primary.repo.as_ref() {
                if let Some(pos) = ranked_candidates
                    .iter()
                    .position(|c| c.matches_url(&primary_repo.url))
                {
                    let chosen = ranked_candidates.remove(pos);
                    ranked_candidates.insert(0, chosen);
                }
            }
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
                inconclusive: incomplete,
                repo: primary.repo.clone(),
                strategy: primary.strategy.clone(),
                platform_repos,
                candidates: ranked_candidates,
                improvements: combined_improvements,
                update_summary: None,
                logs,
            });
        }

        // Genuine candidates were matched, but NONE can be built in this Debian container.
        if let Some(best) = ranked_candidates.first() {
            let link = best
                .releases_url
                .as_deref()
                .unwrap_or(best.repo.url.as_str());
            let reason = best
                .feasibility_reason
                .as_deref()
                .unwrap_or("Not buildable in this Debian Linux server container.");
            logs.push(JobLog::now(
                "warn",
                format!(
                    "[Discovery] Matching project(s) found for {}, but none can be built in this container. {} Releases/instructions: {}",
                    game.title, reason, link
                ),
            ));
            if combined_improvements.is_empty() {
                combined_improvements.push(format!(
                    "Found {}, but it cannot be built in this Debian Linux server container ({}). See releases/instructions: {}",
                    best.repo.name, reason, link
                ));
            }
            return Ok(DiscoveryResult {
                found: true,
                inconclusive: incomplete,
                repo: Some(best.repo.clone()),
                strategy: best.strategy.clone(),
                platform_repos: Vec::new(),
                candidates: ranked_candidates,
                improvements: combined_improvements,
                update_summary: None,
                logs,
            });
        }

        logs.push(JobLog::now(
            "info",
            format!(
                "[{}] Scan completed for TitleID {}: 0 compatible projects across [{}].",
                provider_label,
                game.title_id,
                target_labels.join(", ")
            ),
        ));
        Ok(DiscoveryResult {
            found: false,
            inconclusive: incomplete,
            repo: None,
            strategy: None,
            platform_repos,
            candidates: Vec::new(),
            improvements: vec![format!(
                "No public static recompilation project compatible with {} has been found yet. The server will check again automatically every week.",
                game.title
            )],
            update_summary: None,
            logs,
        })
    }
}

impl Default for OpenCodeProvider {
    fn default() -> Self {
        Self::new()
    }
}

/// True if a failed request for one repository or file says that it is not there, unlike a rate
/// limit, a rejected token or a server error, which say nothing. Not for searches.
fn is_definitive_miss(status: reqwest::StatusCode) -> bool {
    matches!(status.as_u16(), 404 | 410 | 451)
}

/// Formats a GitHub HTTP failure with status code and rate-limit headers when present.
pub fn format_github_http_failure(
    context: &str,
    status: u16,
    ratelimit_remaining: Option<&str>,
    ratelimit_reset: Option<&str>,
) -> String {
    let mut details = Vec::new();
    if let Some(rem) = ratelimit_remaining.map(str::trim).filter(|s| !s.is_empty()) {
        details.push(format!("x-ratelimit-remaining={}", rem));
    }
    if let Some(rst) = ratelimit_reset.map(str::trim).filter(|s| !s.is_empty()) {
        details.push(format!("x-ratelimit-reset={}", rst));
    }
    if details.is_empty() {
        format!("{}: HTTP {}", context, status)
    } else {
        format!("{}: HTTP {} ({})", context, status, details.join(", "))
    }
}

fn format_github_response_error(context: &str, resp: &reqwest::Response) -> String {
    let remaining = resp
        .headers()
        .get("x-ratelimit-remaining")
        .and_then(|v| v.to_str().ok());
    let reset = resp
        .headers()
        .get("x-ratelimit-reset")
        .and_then(|v| v.to_str().ok());
    format_github_http_failure(context, resp.status().as_u16(), remaining, reset)
}

fn format_github_network_error(context: &str, err: &reqwest::Error) -> String {
    format!("{}: network error ({})", context, err)
}

#[derive(Debug, Deserialize)]
struct GithubSearchResponse {
    /// GitHub ran out of time and left out some results
    #[serde(default)]
    incomplete_results: bool,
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
    #[serde(default)]
    topics: Vec<String>,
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

#[derive(Debug, Clone, Default)]
struct CandidateNotes {
    improvements: Vec<String>,
    compatibility_note: Option<String>,
    selection_reason: Option<String>,
}

#[derive(Debug, Clone)]
pub struct CandidateDossier {
    pub full_name: String,
    pub html_url: String,
    pub description: String,
    pub topics: Vec<String>,
    pub language: String,
    pub stars: u64,
    pub default_branch: String,
    pub pushed_at: Option<String>,
    pub release_tag: Option<String>,
    pub release_assets: Vec<String>,
    pub commit_sha: String,
    pub readme_excerpt: String,
}

/// Real capabilities and limitations of the Debian Linux x86_64 build container.
pub const SERVER_BUILD_ENVIRONMENT_SUMMARY: &str = "\
- OS/Arch: Debian Linux x86_64 container (no Windows host, no Wine, no macOS).\n\
- Installed toolchains: clang, lld, gcc/g++, CMake, Ninja, Make, MinGW-w64 (x86_64-w64-mingw32), Rust + Cargo with x86_64-pc-windows-gnu target, Python 3.\n\
- Installed dev libraries: SDL2, Vulkan, shaderc, glslang, SPIRV-Tools, OpenGL/Mesa, X11, Wayland, ALSA, udev, zstd, OpenSSL.\n\
- NOT available (cannot build): Visual Studio (VS2019/VS2022), MSVC / cl.exe / clang-cl / MSBuild / devenv, Windows SDK / WinRT / UWP / WinUI, Microsoft WebView2 SDK, DirectX SDK, Xbox GDK, macOS / Xcode.";

pub fn build_candidate_evaluation_prompt(
    game: &Game,
    catalog_excerpt: &str,
    candidates: &[CandidateDossier],
) -> String {
    build_candidate_evaluation_prompt_inner(game, None, catalog_excerpt, candidates)
}

pub fn build_candidate_evaluation_prompt_for_target(
    game: &Game,
    target_os: TargetOs,
    catalog_excerpt: &str,
    candidates: &[CandidateDossier],
) -> String {
    build_candidate_evaluation_prompt_inner(game, Some(target_os), catalog_excerpt, candidates)
}

fn build_candidate_evaluation_prompt_inner(
    game: &Game,
    target_os: Option<TargetOs>,
    catalog_excerpt: &str,
    candidates: &[CandidateDossier],
) -> String {
    let mut candidate_summary = String::new();
    for (idx, c) in candidates.iter().enumerate() {
        let topics: Vec<String> =
            c.topics.iter().take(MAX_TOPICS).map(|t| one_line(t, MAX_SHORT_FIELD_CHARS)).collect();
        let release_tag = c.release_tag.as_deref().map(|t| one_line(t, MAX_TAG_OR_FILE_CHARS));
        let release_assets: Vec<String> =
            c.release_assets.iter().map(|a| one_line(a, MAX_TAG_OR_FILE_CHARS)).collect();
        candidate_summary.push_str(&format!(
            "\n--- Candidate {} ---\nRepo: {}\nURL: {}\nLanguage: {} | Stars: {} | Pushed: {} | Commit: {} | Latest Release: {:?}\nRelease Assets: {:?}\nDescription: {}\nTopics: {}\nREADME excerpt:\n{}\n",
            idx + 1,
            one_line(&c.full_name, MAX_NAME_CHARS),
            one_line(&c.html_url, MAX_URL_CHARS),
            one_line(&c.language, MAX_SHORT_FIELD_CHARS),
            c.stars,
            one_line(c.pushed_at.as_deref().unwrap_or("unknown"), MAX_SHORT_FIELD_CHARS),
            if c.commit_sha.is_empty() {
                "unknown"
            } else {
                c.commit_sha.as_str()
            },
            release_tag,
            release_assets,
            repo_description(&c.description),
            topics.join(", "),
            quoted(&c.readme_excerpt, MAX_README_CHARS),
        ));
    }

    let console_name = game.console_id.display_name();
    let console_rule = match game.console_id {
        ConsoleId::Switch2 => "5. The user uploaded a Nintendo Switch 2 dump. Prefer open-source Nintendo Switch 2 decompilation or static recompilation projects (or multi-generation projects that explicitly support Switch 2). Do NOT falsely match Switch 1-only repositories that do not support the Switch 2 edition.",
        ConsoleId::Switch => "5. If a repo targets a specific game update or Switch 2 Edition while the user's dump might be Switch 1, still include it if it's the same game title and note the requirement clearly in compatibility_note (do NOT falsely match Switch 2-only repos that cannot use Switch 1 dumps).",
        _ => "5. Only match repositories that explicitly target this game's console platform.",
    };
    let platform_line = match target_os {
        Some(TargetOs::Windows) => "Target OS: Windows x64 portable (cross-compiled from Linux with mingw-w64 / x86_64-pc-windows-gnu or official Windows portable binaries). Reject projects that have zero Windows/PC support.",
        Some(TargetOs::Linux) => "Target OS: Native Linux x86_64 portable (CMake/Ninja/Cargo/Make with SDL/Vulkan/OpenGL, no Win32/DirectX/MSVC lock-in). Prefer repos or active forks with explicit Linux support.",
        Some(TargetOs::Steamdeck) => "Target OS: Steam Deck / SteamOS (Arch-based Linux x86_64, AMD Zen 2 + RDNA 2 / RADV Vulkan, 1280x800 handheld, gamepad support). Prefer Steam Deck-optimized ports/forks or clean native Linux Vulkan+SDL ports; reject Win32/Direct3D-only projects.",
        Some(TargetOs::Macos) => "Target OS: macOS native portable build (Apple Silicon / x86_64). Only match if the repo documents macOS support.",
        None => "Target OS: Windows x64 / Linux portable",
    };

    format!(
        "You are Recompilerr's discovery analyst. Evaluate ALL candidate repositories below and return a RANKED list of GENUINE static recompilation, decompilation, or native PC port projects specifically for the user's {console_name} game.\n\
         \n\
         USER GAME:\n\
         - Console: {console_name} ({console_id})\n\
         - Title: {title}\n\
         - TitleID: {title_id}\n\
         - Uploaded Archive: {rom_name}\n\
         - {platform_line}\n\
         \n\
         SERVER BUILD ENVIRONMENT (evaluate build feasibility strictly against this container):\n\
         {env_summary}\n\
         \n\
         AWESOME-SWITCH-RECOMP CATALOG EXCERPT:\n\
         {catalog}\n\
         \n\
         GITHUB CANDIDATES:\n\
         {candidates}\n\
         \n\
         RULES:\n\
         1. Include ONLY genuine static recompilation / decompilation / native PC projects for THIS EXACT game (do NOT match Mario Kart World for Mario Kart 8 Deluxe, do NOT match iOS-only/Android-only ports without PC support, do NOT match emulators or unrelated libraries).\n\
         2. For EACH genuine candidate, evaluate build feasibility in THIS Debian Linux container:\n\
            - Set \"feasible\": true if it can realistically be built in this container (Rust/Cargo with x86_64-pc-windows-gnu, C/C++ with CMake/Ninja/Make + Clang/GCC/MinGW-w64, Python/scripts, or official portable prebuilt binaries + Linux-runnable builder).\n\
            - Set \"feasible\": false if it requires Visual Studio, MSVC, MSBuild, Windows SDK, WebView2 SDK, WinRT, a native Windows host, Xbox GDK, or macOS/Xcode only, and explain why concisely in \"feasibility_reason\".\n\
         3. Rank \"candidates\" best-first: ALWAYS place build-feasible candidates ahead of non-feasible ones. Within each tier, prefer projects that publish releases, have more stars, and are more actively maintained.\n\
         4. Set \"found\": true whenever at least one genuine matching candidate exists in \"candidates\" (even if all genuine candidates have \"feasible\": false, so the user sees what projects exist and where to find releases or manual build instructions).\n\
         {console_rule}\n\
         6. Infer the REAL build system from the language and README (Rust Cargo, CMake/Ninja, Makefile, Python, or prebuilt launcher/recompiler). Never invent CMake if the repo is Rust. In \"command\", keep the project's own build flags: never raise its optimization level or add LTO.\n\
         7. Write feasibility_reason, selection_reason, improvements, and compatibility_note in concise English.\n\
         8. In \"rejected\", list the candidates above that are wrong on EVERY platform: another game, another console, or not a port or recompilation (for example, a decompilation that only rebuilds the original console binary). Give a short \"reason\" for each one. Never list there a project that you left out because of the Target OS or of this build environment.\n\
         9. Reply ONLY with a single raw JSON object (no markdown, no explanation outside JSON) matching this schema:\n\
         {{\"found\":bool,\"selection_reason\":string|null,\"candidates\":[{{\"repo_full_name\":string,\"repo_url\":string,\"version\":string|null,\"commit_hash\":string|null,\"feasible\":bool,\"feasibility_reason\":string,\"releases_url\":string|null,\"deps\":string|null,\"command\":string|null,\"packaging\":string|null,\"selection_reason\":string|null,\"compatibility_note\":string|null,\"improvements\":[string]}}],\"rejected\":[{{\"repo_full_name\":string,\"reason\":string}}],\"improvements\":[string]}}",
        console_name = console_name,
        console_id = game.console_id.as_str(),
        console_rule = console_rule,
        platform_line = platform_line,
        title = one_line(&game.title, MAX_NAME_CHARS),
        title_id = game.title_id,
        rom_name = one_line(
            game.rom_file_name.as_deref().unwrap_or("unknown.zip"),
            MAX_TAG_OR_FILE_CHARS
        ),
        env_summary = SERVER_BUILD_ENVIRONMENT_SUMMARY,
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
    )
}

/// The end of the log of a failed build, one line for each entry.
fn diagnosis_log(error_logs: &[JobLog]) -> String {
    let start = error_logs.len().saturating_sub(MAX_DIAGNOSIS_LINES);
    let lines: Vec<String> = error_logs[start..]
        .iter()
        .map(|l| format!("[{}] {} {}", l.level, l.ts, one_line(&l.msg, MAX_DIAGNOSIS_LINE_CHARS)))
        .collect();
    lines.join("\n")
}

#[derive(Debug, Clone, Deserialize)]
pub struct AiTriageCandidate {
    pub repo_full_name: Option<String>,
    pub repo_url: Option<String>,
    pub version: Option<String>,
    pub commit_hash: Option<String>,
    pub feasible: Option<bool>,
    pub feasibility_reason: Option<String>,
    pub releases_url: Option<String>,
    pub deps: Option<String>,
    pub command: Option<String>,
    pub packaging: Option<String>,
    pub selection_reason: Option<String>,
    pub compatibility_note: Option<String>,
    #[serde(default)]
    pub improvements: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
struct RawAiTriageDecision {
    #[serde(default)]
    found: bool,
    #[serde(default)]
    candidates: Vec<AiTriageCandidate>,
    /// Free-form, so that a mistake of the model here does not lose its whole answer
    #[serde(default)]
    rejected: serde_json::Value,
    // Legacy single-object response fields for backward compatibility:
    repo_full_name: Option<String>,
    repo_url: Option<String>,
    version: Option<String>,
    commit_hash: Option<String>,
    feasible: Option<bool>,
    feasibility_reason: Option<String>,
    releases_url: Option<String>,
    deps: Option<String>,
    command: Option<String>,
    packaging: Option<String>,
    selection_reason: Option<String>,
    compatibility_note: Option<String>,
    #[serde(default)]
    improvements: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct ParsedTriageDecision {
    pub found: bool,
    pub candidates: Vec<AiTriageCandidate>,
    /// Name and reason of the projects that no platform can use, for example of another console
    pub rejected: Vec<(String, String)>,
    pub selection_reason: Option<String>,
    pub improvements: Vec<String>,
}

#[derive(Debug, Clone, Default)]
pub struct CandidateMeta {
    pub stars: u64,
    pub has_release: bool,
    pub pushed_at: Option<String>,
    /// Its texts do not tell for sure that it is for the console of the game
    pub unsure_console: bool,
    /// Preserves caller/model ordering when feasibility and repository signals tie.
    pub original_order: usize,
}

pub fn parse_ai_triage_decision(raw: &str) -> Result<ParsedTriageDecision, String> {
    let json_str = extract_json_object(raw)
        .ok_or_else(|| format!("OpenCode did not return valid JSON: {}", raw))?;
    let parsed = serde_json::from_str::<RawAiTriageDecision>(json_str)
        .map_err(|e| format!("failed to parse OpenCode JSON ({}): {}", e, json_str))?;

    let mut raw_candidates = parsed.candidates;
    if raw_candidates.is_empty()
        && parsed.found
        && (parsed.repo_full_name.is_some() || parsed.repo_url.is_some())
    {
        raw_candidates.push(AiTriageCandidate {
            repo_full_name: parsed.repo_full_name,
            repo_url: parsed.repo_url,
            version: parsed.version,
            commit_hash: parsed.commit_hash,
            feasible: parsed.feasible,
            feasibility_reason: parsed.feasibility_reason,
            releases_url: parsed.releases_url,
            deps: parsed.deps,
            command: parsed.command,
            packaging: parsed.packaging,
            selection_reason: parsed.selection_reason.clone(),
            compatibility_note: parsed.compatibility_note,
            improvements: parsed.improvements.clone(),
        });
    }

    let mut candidates = Vec::new();
    let mut seen_urls = HashSet::new();
    for mut cand in raw_candidates {
        let mut name = cand
            .repo_full_name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(String::from);
        let mut url = cand
            .repo_url
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(String::from);

        if url.is_none() {
            if let Some(ref slug) = name {
                if slug.contains('/') && !slug.contains(' ') {
                    url = Some(format!("https://github.com/{}", slug.trim_matches('/')));
                }
            }
        }
        if name.is_none() {
            if let Some(ref u) = url {
                name = extract_github_repo_slugs(u).into_iter().next().or_else(|| Some(u.clone()));
            }
        }

        let (Some(final_name), Some(final_url)) = (name, url) else {
            continue;
        };
        let norm = ProjectCandidate::normalize_url(&final_url);
        if norm.is_empty() || !seen_urls.insert(norm) {
            continue;
        }
        cand.repo_full_name = Some(final_name);
        cand.repo_url = Some(final_url);
        candidates.push(cand);
    }

    let rejected = parsed
        .rejected
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|entry| {
            let text = |key: &str| entry[key].as_str().map(str::trim).filter(|s| !s.is_empty());
            Some((text("repo_full_name")?.to_string(), text("reason")?.to_string()))
        })
        .collect();

    let found = !candidates.is_empty();
    Ok(ParsedTriageDecision {
        found,
        candidates,
        rejected,
        selection_reason: parsed.selection_reason,
        improvements: parsed.improvements,
    })
}

/// Only sold with console SDKs. Projects that need it rebuild the original console binary.
const CONSOLE_COMPILER_BLOCKER: (&[&str], &str) =
    (&["armcc", "rvct"], "the ARM compiler of a console SDK (armcc / RVCT)");

const CONTAINER_BLOCKER_PATTERNS: &[(&[&str], &str)] = &[
    (
        &[
            "visual studio",
            "vs2017",
            "vs2019",
            "vs2022",
            "vs 2017",
            "vs 2019",
            "vs 2022",
            "vs build tools",
            "visual c++ build tools",
            "visual c++",
            "msbuild",
            "devenv",
            "vcvars",
            "vcvars64",
            "vcvarsall",
        ],
        "Visual Studio / MSBuild",
    ),
    (&["msvc", "clang-cl", "cl.exe"], "MSVC toolchain"),
    (&["webview2", "microsoft.web.webview2"], "Microsoft WebView2 SDK"),
    (
        &["windows sdk", "windows 10 sdk", "windows 11 sdk", "winsdk"],
        "Windows SDK",
    ),
    (
        &["winrt", "c++/winrt", "uwp", "windows app sdk", "winui"],
        "Windows Runtime / WinUI SDK",
    ),
    (&["xbox gdk", "microsoft gdk"], "Xbox GDK"),
    (&["directx sdk", "dxsdk"], "DirectX SDK"),
    CONSOLE_COMPILER_BLOCKER,
    (
        &[
            "windows only",
            "windows-only",
            "requires windows",
            "native windows",
            "windows host",
            "windows development environment",
        ],
        "a native Windows host",
    ),
    (
        &[
            "xcode only",
            "xcode-only",
            "macos only",
            "macos-only",
            "requires macos",
            "xcodebuild",
        ],
        "macOS / Xcode",
    ),
];

/// Blockers that still make a repository unbuildable in Debian Linux even if a README mentions Linux elsewhere.
const HARD_README_BLOCKER_PATTERNS: &[(&[&str], &str)] = &[
    (&["webview2", "microsoft.web.webview2"], "Microsoft WebView2 SDK"),
    (
        &["winrt", "c++/winrt", "uwp", "windows app sdk", "winui"],
        "Windows Runtime / WinUI SDK",
    ),
    (&["xbox gdk", "microsoft gdk"], "Xbox GDK"),
    (
        &[
            "windows only",
            "windows-only",
            "requires windows",
            "assume a windows development environment",
            "assumes a windows development environment",
        ],
        "a native Windows host",
    ),
    CONSOLE_COMPILER_BLOCKER,
    (
        &[
            "xcode only",
            "xcode-only",
            "macos only",
            "macos-only",
            "requires macos",
        ],
        "macOS / Xcode",
    ),
];

fn has_non_negated_token(hay_lower: &str, needle: &str, allow_negation: bool) -> bool {
    let bytes = hay_lower.as_bytes();
    let mut start = 0;
    while let Some(rel) = hay_lower[start..].find(needle) {
        let pos = start + rel;
        let end = pos + needle.len();
        start = pos + needle.len().max(1);

        let left_ok = pos == 0 || !bytes[pos - 1].is_ascii_alphanumeric();
        let right_ok = end == bytes.len() || !bytes[end].is_ascii_alphanumeric();
        if !left_ok || !right_ok {
            continue;
        }
        if !allow_negation || !is_negated_in_clause(hay_lower, pos) {
            return true;
        }
    }
    false
}

fn is_negated_in_clause(hay_lower: &str, pos: usize) -> bool {
    let prefix_start = hay_lower[..pos]
        .rfind(['.', ';', '\n'])
        .map(|i| i + 1)
        .unwrap_or(0);
    let clause_prefix = &hay_lower[prefix_start..pos];
    let window = if clause_prefix.len() > 64 {
        let mut idx = clause_prefix.len() - 64;
        while !clause_prefix.is_char_boundary(idx) {
            idx += 1;
        }
        &clause_prefix[idx..]
    } else {
        clause_prefix
    };

    const NEGATIONS: &[&str] = &[
        "no ",
        "not require",
        "not need",
        "doesn't require",
        "does not require",
        "doesn't need",
        "does not need",
        "don't need",
        "do not need",
        "instead of ",
        "rather than ",
        "avoid ",
        "avoids ",
        "no longer requires",
    ];
    if NEGATIONS.iter().any(|n| window.contains(n)) {
        return true;
    }
    if contains_standalone_word(window, "not") {
        // E.g. "not Windows-only, runs on Linux" (without matching "cannot ").
        return true;
    }
    if window.contains("without ") {
        // "builds without Visual Studio" is a negation, whereas "cannot build without Visual Studio" is a requirement.
        const FAILURE_WORDS: &[&str] = &["cannot", "can't", "unable", "impossible", "fails", "blocked"];
        if !FAILURE_WORDS.iter().any(|w| clause_prefix.contains(w)) {
            return true;
        }
    }
    false
}

fn contains_standalone_word(haystack: &str, word: &str) -> bool {
    let bytes = haystack.as_bytes();
    let mut offset = 0;
    while let Some(pos) = haystack[offset..].find(word) {
        let start = offset + pos;
        let end = start + word.len();
        offset = end;
        let left_ok = start == 0 || !bytes[start - 1].is_ascii_alphanumeric();
        let right_ok = end == bytes.len() || !bytes[end].is_ascii_alphanumeric();
        if left_ok && right_ok {
            return true;
        }
    }
    false
}

fn detect_blockers_in_text(
    text: &str,
    patterns: &[(&[&str], &'static str)],
    allow_negation: bool,
    out: &mut Vec<&'static str>,
) {
    let low = text.to_ascii_lowercase();
    for (needles, label) in patterns {
        if out.contains(label) {
            continue;
        }
        if needles
            .iter()
            .any(|needle| has_non_negated_token(&low, needle, allow_negation))
        {
            out.push(*label);
        }
    }
}

fn format_blocker_reason(blockers: &[&str]) -> String {
    let verb = if blockers.len() == 1 { "is" } else { "are" };
    format!(
        "Requires {}, which {} not available in this Debian Linux server container.",
        blockers.join(", "),
        verb
    )
}

/// Deterministic container-feasibility check that catches unmistakable blockers (Visual Studio,
/// MSVC, MSBuild, Windows SDK, WebView2, Xbox GDK, macOS/Xcode-only) even if the model
/// optimistically marked a candidate as feasible.
pub fn assess_candidate_feasibility(
    _repo: &GameRepoInfo,
    strategy: Option<&BuildStrategy>,
    model_feasible: Option<bool>,
    model_reason: Option<&str>,
) -> (bool, Option<String>) {
    let cleaned_model_reason = model_reason
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from);

    let mut blockers = Vec::new();
    if let Some(strat) = strategy {
        detect_blockers_in_text(&strat.deps, CONTAINER_BLOCKER_PATTERNS, true, &mut blockers);
        detect_blockers_in_text(
            &strat.command,
            CONTAINER_BLOCKER_PATTERNS,
            true,
            &mut blockers,
        );
        detect_blockers_in_text(
            &strat.packaging,
            CONTAINER_BLOCKER_PATTERNS,
            true,
            &mut blockers,
        );
    }
    if let Some(reason) = cleaned_model_reason.as_deref() {
        detect_blockers_in_text(reason, CONTAINER_BLOCKER_PATTERNS, true, &mut blockers);
    }

    if !blockers.is_empty() {
        let reason = match (model_feasible, cleaned_model_reason) {
            (Some(false), Some(r)) => r,
            _ => format_blocker_reason(&blockers),
        };
        return (false, Some(reason));
    }

    if model_feasible == Some(false) {
        let reason = cleaned_model_reason.unwrap_or_else(|| {
            "Not buildable in this Debian Linux server container.".to_string()
        });
        return (false, Some(reason));
    }

    (true, cleaned_model_reason)
}

/// True for a decompilation whose goal is to get the original console binary again. False if its
/// texts say that it can also be played on a PC, or if they do not make the goal clear.
fn is_matching_decompilation(text_low: &str) -> bool {
    const PORT_SIGNS: &[&str] = &[
        "recomp",
        "recompilation",
        "recompiled",
        "recompiler",
        "pc port",
        "pc version",
        "native port",
        "native pc",
        "ported to",
        "playable",
        "runs on windows",
        "runs on linux",
        "runs natively",
    ];
    const MATCHING_SIGNS: &[&str] = &[
        "matching",
        "non-matching",
        "baserom",
        "byte-perfect",
        "byte-for-byte",
        "objdiff",
        "not playable",
        "cannot be played",
        "not produce a playable",
        "not a port",
        "wip decompilation",
        "work-in-progress decompilation",
        "recreate a source code",
        "recreate source code",
        // Only counts below if it is negated: "It does not produce a PC port"
        "pc port",
    ];
    let text = text_low.replace('*', ""); // Markdown emphasis in the middle of a phrase
    text.contains("decomp")
        && MATCHING_SIGNS.iter().any(|sign| has_non_negated_token(&text, sign, false))
        && !PORT_SIGNS.iter().any(|sign| has_non_negated_token(&text, sign, true))
}

/// Deterministic README/description feasibility check used when AI evaluation is unavailable.
pub fn assess_readme_feasibility(readme: &str, description: &str) -> (bool, Option<String>) {
    let combined = format!("{} {}", description, readme);
    let mut hard_blockers = Vec::new();
    detect_blockers_in_text(
        &combined,
        HARD_README_BLOCKER_PATTERNS,
        true,
        &mut hard_blockers,
    );
    if !hard_blockers.is_empty() {
        return (false, Some(format_blocker_reason(&hard_blockers)));
    }

    let mut tool_blockers = Vec::new();
    detect_blockers_in_text(
        &combined,
        CONTAINER_BLOCKER_PATTERNS,
        true,
        &mut tool_blockers,
    );
    if !tool_blockers.is_empty() {
        let low = combined.to_ascii_lowercase();
        let mentions_linux_or_cross = [
            "linux",
            "debian",
            "ubuntu",
            "mingw",
            "x86_64-pc-windows-gnu",
            "x86_64-w64-mingw32",
            "cross-compil",
        ]
        .iter()
        .any(|kw| low.contains(kw));
        if !mentions_linux_or_cross {
            return (false, Some(format_blocker_reason(&tool_blockers)));
        }
    }

    (true, None)
}

/// Deterministically ranks candidates: viable candidates (`feasible && discarded_reason.is_none()`)
/// ALWAYS sort ahead of non-viable ones, and then the ones that are known to be for the console of
/// the game; within each tier, candidates with releases, more stars, and more recent activity sort first, preserving original order as a deterministic tiebreaker.
pub fn rank_candidates(
    mut candidates: Vec<(ProjectCandidate, CandidateMeta)>,
) -> Vec<ProjectCandidate> {
    candidates.sort_by(|(a_cand, a_meta), (b_cand, b_meta)| {
        b_cand
            .is_viable()
            .cmp(&a_cand.is_viable())
            .then_with(|| b_cand.feasible.cmp(&a_cand.feasible))
            .then_with(|| a_meta.unsure_console.cmp(&b_meta.unsure_console))
            .then_with(|| b_meta.has_release.cmp(&a_meta.has_release))
            .then_with(|| b_meta.stars.cmp(&a_meta.stars))
            .then_with(|| b_meta.pushed_at.cmp(&a_meta.pushed_at))
            .then_with(|| a_meta.original_order.cmp(&b_meta.original_order))
    });
    candidates.into_iter().map(|(c, _)| c).collect()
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
        queries.push(format!("{} switch linux OR steamdeck OR vulkan port OR recomp", clean));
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

fn candidate_matches_target(c: &CandidateDossier, target_os: TargetOs) -> bool {
    let full_hay_low = format!(
        "{} {} {} {:?}",
        c.full_name, c.description, c.readme_excerpt, c.release_assets
    )
    .to_ascii_lowercase()
    // The compiler of N64 decompilations, not a platform
    .replace("mips-linux", "mips");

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

/// What the AI said about the candidates while it evaluated the platforms, without what depends on
/// the platform. For the platforms for which it did not answer.
struct SiblingEvaluations {
    /// Projects that it listed for at least one platform, even if it cannot be built there: they are
    /// ports of this game for this console.
    genuine: HashSet<String>,
    /// Reason for each project that no platform can use
    rejected: HashMap<String, String>,
}

impl SiblingEvaluations {
    fn new<'a>(
        decisions: impl Iterator<Item = &'a ParsedTriageDecision>,
        candidates: &[CandidateDossier],
    ) -> Self {
        let mut genuine = HashSet::new();
        let mut rejected = HashMap::new();
        for decision in decisions {
            for listed in &decision.candidates {
                let url = ProjectCandidate::normalize_url(listed.repo_url.as_deref().unwrap_or(""));
                let name = listed.repo_full_name.as_deref().unwrap_or("");
                let known = candidates.iter().find(|c| {
                    c.full_name.eq_ignore_ascii_case(name)
                        || ProjectCandidate::normalize_url(&c.html_url) == url
                });
                genuine.extend(known.map(|c| c.full_name.to_ascii_lowercase()));
            }
            for (name, reason) in &decision.rejected {
                rejected.entry(name.to_ascii_lowercase()).or_insert_with(|| reason.clone());
            }
        }
        rejected.retain(|name, _| !genuine.contains(name));
        Self { genuine, rejected }
    }
}

/// Candidates that can be for this game and platform, each with whether its console is unsure, and
/// a note for each project of this game that was left out.
fn deterministic_matching_candidates_for_target<'a>(
    game: &Game,
    target_os: TargetOs,
    candidates: &'a [CandidateDossier],
    catalog_repos: &[String],
    siblings: &SiblingEvaluations,
) -> (Vec<(&'a CandidateDossier, bool)>, Vec<String>) {
    let mut matched: Vec<(&'a CandidateDossier, bool)> = Vec::new();
    let mut skipped = Vec::new();
    for c in candidates {
        let name = c.full_name.to_ascii_lowercase();
        let is_genuine = siblings.genuine.contains(&name);
        let readme_head: String = c.readme_excerpt.lines().take(5).collect::<Vec<_>>().join(" ");
        let topics = c.topics.join(" ");
        let identity_hay = format!("{} {} {} {}", c.full_name, c.description, topics, readme_head);
        let full_hay_low = format!("{} {}", identity_hay, c.readme_excerpt).to_ascii_lowercase();
        let is_recomp = full_hay_low.contains("recomp")
            || full_hay_low.contains("decomp")
            || full_hay_low.contains("native pc")
            || full_hay_low.contains("native port")
            || full_hay_low.contains("static recompilation");
        let matches_game = text_matches_game(&game.title, &game.title_id, &identity_hay);
        if !is_genuine && !(is_recomp && matches_game) {
            continue;
        }

        let is_in_catalog = catalog_repos.iter().any(|slug| slug.eq_ignore_ascii_case(&c.full_name));
        let evidence =
            console_evidence(game.console_id, &game.title_id, &identity_hay, &c.readme_excerpt);
        let mut unsure_console = false;
        let problem = if is_genuine {
            None
        } else if let Some(reason) = siblings.rejected.get(&name) {
            Some(format!("the AI rejected it for every platform: {}", reason))
        } else if is_matching_decompilation(&full_hay_low) {
            // Not listed as infeasible: a game whose only project is infeasible is not searched again
            Some("it is a decompilation that rebuilds the console binary, not a port".to_string())
        } else {
            match evidence {
                ConsoleEvidence::Right => None,
                ConsoleEvidence::Other(console) => Some(format!("it is for {}", console)),
                // Almost always a project for the first Switch
                ConsoleEvidence::Unknown
                    if game.console_id == ConsoleId::Switch2 && !is_in_catalog =>
                {
                    Some("it does not mention Nintendo Switch 2".to_string())
                }
                ConsoleEvidence::Unsure | ConsoleEvidence::Unknown => {
                    unsure_console = !is_in_catalog;
                    None
                }
            }
        };
        let problem = problem.or_else(|| {
            (!candidate_matches_target(c, target_os))
                .then(|| format!("it does not mention support for {}", target_os.display_name()))
        });
        match problem {
            Some(problem) => {
                let problem = problem.trim_end_matches('.');
                skipped.push(format!("Skipped {}: {}.", c.full_name, problem));
            }
            None => matched.push((c, unsure_console)),
        }
    }
    matched.sort_by_key(|(c, _)| std::cmp::Reverse(candidate_platform_score(c, target_os)));
    (matched, skipped)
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
                    let stdout = command_text(&out.stdout);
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
                    search_pending: false,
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
            let simulated_candidate = ProjectCandidate {
                releases_url: ProjectCandidate::default_releases_url(&shared_repo.url),
                repo: shared_repo.clone(),
                strategy: primary_strategy.clone(),
                feasible: true,
                feasibility_reason: Some(
                    "Compatible with the Debian Linux server container (Clang, CMake, Ninja, mingw-w64)."
                        .to_string(),
                ),
                feasibility_source: None,
                discarded_reason: None,
                platform_verdicts: Vec::new(),
            };

            return Ok(DiscoveryResult {
                found: true,
                inconclusive: false,
                repo: Some(shared_repo),
                strategy: primary_strategy,
                platform_repos,
                candidates: vec![simulated_candidate],
                improvements: vec![
                    "Native 60 FPS unlocked frame pacing with AOT Vulkan shader pipeline."
                        .to_string(),
                    "Zero-install portable bundle with automatic controller mapping.".to_string(),
                ],
                update_summary: None,
                logs,
            });
        }

        let opencode_cli = opencode_token
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .map(|tok| (tok, opencode_model, opencode_fallback_model));

        self.discover_project_internal(
            game,
            &targets,
            "OpenCode",
            opencode_cli,
            None,
            github_token,
            progress_tx,
        )
        .await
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
                    diagnosis_log(error_logs)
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
            .map(|l| l.msg.trim_end_matches('.'))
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

        let registry = AiProviderRegistry::new(
            cfg.agent_home_dir.clone(),
            cfg.model.clone(),
            self.simulate_mode,
        );
        let provider_label = format!("{} / {}", cfg.provider.display_name(), cfg.transport.as_str());
        self.discover_project_internal(
            game,
            enabled_targets,
            &provider_label,
            None,
            Some((cfg, &registry)),
            github_token,
            progress_tx,
        )
        .await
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
            let prompt = format!(
                "Explain in 2-3 clear English sentences why this static recompilation build failed for {} ({}) and what the user should do. No markdown headings.\n\nLOGS:\n{}",
                game.title,
                game.title_id,
                diagnosis_log(error_logs)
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
