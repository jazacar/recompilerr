use std::sync::Arc;
use std::time::Duration;

use chrono::Utc;
use reqwest::Client;
use tokio::sync::broadcast;

use crate::config::ServerConfig;
use crate::data::model::console_id::ConsoleId;
use crate::data::model::game::Game;
use crate::data::model::sse_event::SseEvent;
use crate::data::repo::game_repository::GameRepository;
use crate::util::app_logger;

const MIN_COVER_BYTES: usize = 2 * 1024;
const MAX_COVER_BYTES: usize = 15 * 1024 * 1024;

pub struct CoverFetcher {
    http: Client,
    config: Arc<ServerConfig>,
    game_repo: Arc<dyn GameRepository>,
    sse_tx: broadcast::Sender<SseEvent>,
}

impl CoverFetcher {
    pub fn new(
        config: Arc<ServerConfig>,
        game_repo: Arc<dyn GameRepository>,
        sse_tx: broadcast::Sender<SseEvent>,
    ) -> Self {
        let http = Client::builder()
            .timeout(Duration::from_secs(12))
            .user_agent("Recompilerr/1.0 (+https://github.com/recompilerr)")
            .build()
            .unwrap_or_else(|_| Client::new());
        Self {
            http,
            config,
            game_repo,
            sse_tx,
        }
    }

    pub fn spawn_fetch_if_missing(self: &Arc<Self>, game_id: String) {
        if self.config.simulate_pipeline {
            return;
        }
        let fetcher = Arc::clone(self);
        tokio::spawn(async move {
            if let Err(err) = fetcher.fetch_and_save_cover(&game_id, false).await {
                app_logger::warn(
                    "CoverFetcher::spawn_fetch_if_missing",
                    &format!("game={} cover fetch skipped/failed: {}", game_id, err),
                );
            }
        });
    }

    pub fn spawn_backfill_missing_covers(self: &Arc<Self>) {
        if self.config.simulate_pipeline {
            return;
        }
        let fetcher = Arc::clone(self);
        tokio::spawn(async move {
            let Ok(games) = fetcher.game_repo.list(None, None, None, None).await else {
                return;
            };
            for game in games {
                let missing_file = game
                    .cover_path
                    .as_deref()
                    .map(|p| p.trim().is_empty() || !std::path::Path::new(p).exists())
                    .unwrap_or(true);
                if missing_file {
                    if let Err(err) = fetcher.fetch_and_save_cover(&game.id, false).await {
                        app_logger::debug(
                            "CoverFetcher::backfill",
                            &format!("no online cover for {}: {}", game.id, err),
                        );
                    }
                }
            }
        });
    }

    pub async fn fetch_and_save_cover(
        &self,
        game_id: &str,
        overwrite_existing: bool,
    ) -> Result<Option<Game>, String> {
        let Some(mut game) = self
            .game_repo
            .find_by_id(game_id)
            .await
            .map_err(|e| e.to_string())?
        else {
            return Err(format!("game '{}' not found", game_id));
        };

        if !overwrite_existing {
            let has_existing_file = game
                .cover_path
                .as_deref()
                .map(|p| !p.trim().is_empty() && std::path::Path::new(p).exists())
                .unwrap_or(false);
            if has_existing_file {
                return Ok(Some(game));
            }
        }

        let Some((bytes, ext, source)) = self
            .fetch_cover_bytes(game.console_id, &game.title, &game.title_id)
            .await
        else {
            return Ok(None);
        };

        // Re-read game right before saving so we don't clobber concurrent build/discovery state
        let Some(mut latest) = self
            .game_repo
            .find_by_id(game_id)
            .await
            .map_err(|e| e.to_string())?
        else {
            return Ok(None);
        };

        if !overwrite_existing {
            let already_has_file = latest
                .cover_path
                .as_deref()
                .map(|p| !p.trim().is_empty() && std::path::Path::new(p).exists())
                .unwrap_or(false);
            if already_has_file {
                return Ok(Some(latest));
            }
        }

        if let Some(old_path) = &latest.cover_path {
            let _ = std::fs::remove_file(old_path);
        }

        let covers_dir = self.config.covers_dir();
        std::fs::create_dir_all(&covers_dir)
            .map_err(|e| format!("failed to create covers dir: {}", e))?;

        let cover_path = covers_dir.join(format!("{}.{}", latest.id, ext));
        std::fs::write(&cover_path, &bytes)
            .map_err(|e| format!("failed to write fetched cover: {}", e))?;

        let ts = Utc::now().timestamp();
        latest.cover_path = Some(cover_path.to_string_lossy().to_string());
        latest.cover_url = Some(format!("/api/v1/games/{}/cover?v={}", latest.id, ts));
        latest.updated_at = Utc::now().to_rfc3339();
        game = self
            .game_repo
            .upsert(&latest)
            .await
            .map_err(|e| e.to_string())?;

        let _ = self
            .sse_tx
            .send(SseEvent::GameUpdated(Box::new(game.clone())));

        app_logger::info(
            "CoverFetcher::fetch_and_save_cover",
            &format!(
                "saved online cover for game={} from {} ({} bytes, .{})",
                game.id,
                source,
                bytes.len(),
                ext
            ),
        );

        Ok(Some(game))
    }

    pub async fn fetch_cover_bytes(
        &self,
        console_id: ConsoleId,
        title: &str,
        title_id: &str,
    ) -> Option<(Vec<u8>, &'static str, &'static str)> {
        if console_id == ConsoleId::Switch {
            // 1. Official Nintendo Europe Search API (prefer vertical 500x809 PEGI packshots, then 500x500 official art)
            if let Some((url, is_packshot)) = self.search_nintendo_eu_cover_url(title).await {
                if is_packshot {
                    if let Some((bytes, ext)) = self.download_verified_image(&url).await {
                        return Some((bytes, ext, "nintendo-eu-packshot"));
                    }
                } else {
                    // Save official square art candidate, but try TitleID-exact Tinfoil / Nintendo art
                    if let Some((bytes, ext)) = self.download_verified_image(&url).await {
                        return Some((bytes, ext, "nintendo-eu-official"));
                    }
                }
            }

            // 2. Official eShop artwork directly by normalized Switch base TitleID (via Tinfoil CDN)
            if let Some(base_tid) = normalize_switch_base_title_id(title_id) {
                let url = format!("https://tinfoil.media/ti/{}/512/512", base_tid);
                if let Some((bytes, ext)) = self.download_verified_image(&url).await {
                    return Some((bytes, ext, "tinfoil-titleid"));
                }
            }
        }

        // 3. Universal fallback across consoles (Switch / N64 / Xbox 360): Wikipedia REST summary image
        if let Some(url) = self.search_wikipedia_cover_url(title).await {
            if let Some((bytes, ext)) = self.download_verified_image(&url).await {
                return Some((bytes, ext, "wikipedia"));
            }
        }

        None
    }

    async fn search_nintendo_eu_cover_url(&self, title: &str) -> Option<(String, bool)> {
        let clean = title.trim();
        if clean.is_empty() {
            return None;
        }

        for locale in ["es", "en"] {
            let endpoint = format!("https://searching.nintendo-europe.com/{}/select", locale);
            let resp = match self
                .http
                .get(&endpoint)
                .query(&[
                    ("q", clean),
                    ("fq", "type:GAME AND system_type:nintendoswitch*"),
                    ("rows", "6"),
                    ("wt", "json"),
                ])
                .send()
                .await
            {
                Ok(r) if r.status().is_success() => r,
                _ => continue,
            };

            let Ok(json) = resp.json::<serde_json::Value>().await else {
                continue;
            };
            let Some(docs) = json
                .get("response")
                .and_then(|r| r.get("docs"))
                .and_then(|d| d.as_array())
            else {
                continue;
            };

            if let Some(found) = pick_best_nintendo_eu_image(clean, docs) {
                return Some(found);
            }
        }

        None
    }

    async fn search_wikipedia_cover_url(&self, title: &str) -> Option<String> {
        let clean = title.trim();
        if clean.is_empty() {
            return None;
        }
        let slug = clean.replace(' ', "_");
        let url = format!(
            "https://en.wikipedia.org/api/rest_v1/page/summary/{}",
            percent_encode_path_segment(&slug)
        );
        let resp = self.http.get(&url).send().await.ok()?;
        if !resp.status().is_success() {
            return None;
        }
        let json = resp.json::<serde_json::Value>().await.ok()?;
        json.get("originalimage")
            .or_else(|| json.get("thumbnail"))
            .and_then(|img| img.get("source"))
            .and_then(|s| s.as_str())
            .filter(|s| s.starts_with("http"))
            .map(String::from)
    }

    async fn download_verified_image(&self, url: &str) -> Option<(Vec<u8>, &'static str)> {
        let resp = self.http.get(url).send().await.ok()?;
        if !resp.status().is_success() {
            return None;
        }
        let bytes = resp.bytes().await.ok()?;
        if bytes.len() < MIN_COVER_BYTES || bytes.len() > MAX_COVER_BYTES {
            return None;
        }
        let ext = detect_cover_bytes_extension(&bytes)?;
        Some((bytes.to_vec(), ext))
    }
}

fn percent_encode_path_segment(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for byte in input.as_bytes() {
        let b = *byte;
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{:02X}", b));
        }
    }
    out
}

pub fn normalize_switch_base_title_id(title_id: &str) -> Option<String> {
    let trimmed = title_id.trim().to_ascii_uppercase();
    if trimmed.len() != 16 || !trimmed.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    // Switch base game TitleIDs end in 000 (updates end in 800, DLC in 001..7FF)
    Some(format!("{}000", &trimmed[..13]))
}

pub fn detect_cover_bytes_extension(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(&[0x89, 0x50, 0x4E, 0x47]) {
        return Some("png");
    }
    if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        return Some("jpg");
    }
    if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        return Some("webp");
    }
    None
}

fn normalize_title_tokens(raw: &str) -> Vec<String> {
    raw.to_ascii_lowercase()
        .replace(
            [':', '-', '–', '—', '_', '+', '(', ')', '[', ']', '\'', '!', '?', '.', ','],
            " ",
        )
        .split_whitespace()
        .map(String::from)
        .collect()
}

pub fn pick_best_nintendo_eu_image(
    target_title: &str,
    docs: &[serde_json::Value],
) -> Option<(String, bool)> {
    let target_tokens = normalize_title_tokens(target_title);
    if target_tokens.is_empty() {
        return None;
    }
    let target_joined = target_tokens.join(" ");

    let mut best_score = 0i32;
    let mut best_choice: Option<(String, bool)> = None;

    for doc in docs {
        let Some(doc_title) = doc.get("title").and_then(|v| v.as_str()) else {
            continue;
        };
        let doc_tokens = normalize_title_tokens(doc_title);
        if doc_tokens.is_empty() {
            continue;
        }
        let doc_joined = doc_tokens.join(" ");

        let mut score = if doc_joined == target_joined {
            100
        } else if doc_joined.starts_with(&target_joined) {
            75 - (doc_tokens.len().saturating_sub(target_tokens.len()) as i32 * 6)
        } else {
            let matched = target_tokens
                .iter()
                .filter(|t| doc_tokens.contains(t))
                .count() as i32;
            let total = target_tokens.len() as i32;
            if matched * 2 < total {
                continue;
            }
            (matched * 60) / total
                - (doc_tokens.len().abs_diff(target_tokens.len()) as i32 * 8)
        };

        // Extract best image URL on this doc: vertical 500x809 packshot > square 500x500 official art
        let image_url = doc
            .get("image_url")
            .and_then(|v| v.as_str())
            .filter(|s| s.starts_with("http"));
        let sq_url = doc
            .get("image_url_sq_s")
            .and_then(|v| v.as_str())
            .filter(|s| s.starts_with("http"));

        let (chosen_url, is_packshot) = if let Some(url) = image_url {
            let packshot = url.contains("packshot") || url.contains("PS_NSwitch");
            if packshot {
                (url, true)
            } else if let Some(sq) = sq_url {
                (sq, false)
            } else {
                (url, false)
            }
        } else if let Some(sq) = sq_url {
            (sq, false)
        } else {
            continue;
        };

        if is_packshot {
            score += 8;
        }

        if score > best_score {
            best_score = score;
            best_choice = Some((chosen_url.to_string(), is_packshot));
        }
    }

    if best_score >= 45 {
        best_choice
    } else {
        None
    }
}
