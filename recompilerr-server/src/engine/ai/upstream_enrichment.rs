use std::collections::HashSet;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use chrono::{DateTime, Utc};
use reqwest::{redirect, Client};
use serde::Deserialize;

use crate::data::model::game::normalize_repo_identity;
use crate::data::model::upstream_author::UpstreamAuthor;
use crate::data::model::upstream_contributor::UpstreamContributor;
use crate::data::model::upstream_funding_link::UpstreamFundingLink;
use crate::data::model::upstream_project_metadata::UpstreamProjectMetadata;
use crate::data::model::upstream_social_link::UpstreamSocialLink;
use crate::data::repo::upstream_metadata_repository::UpstreamMetadataRepository;
use crate::util::app_logger;
use crate::util::outside_text::repo_description;

const CACHE_TTL_SECS: i64 = 24 * 60 * 60;
const MAX_README_HTML_CHARS: usize = 40_000;

pub struct UpstreamEnrichmentService {
    http: Client,
    repo: Arc<dyn UpstreamMetadataRepository>,
    /// If false, it does the same as when GitHub does not answer
    is_online: bool,
}

impl UpstreamEnrichmentService {
    pub fn new(repo: Arc<dyn UpstreamMetadataRepository>, is_online: bool) -> Self {
        let http = Client::builder()
            .timeout(Duration::from_secs(12))
            .user_agent("Recompilerr/1.0 (+https://github.com/jazacar/recompilerr)")
            .build()
            .unwrap_or_else(|_| Client::new());
        Self { http, repo, is_online }
    }

    pub async fn enrich_repo(
        &self,
        repo_url: &str,
        github_token: Option<&str>,
        force_refresh: bool,
    ) -> Option<UpstreamProjectMetadata> {
        let normalized = normalize_repo_identity(repo_url);
        if normalized.is_empty() {
            return None;
        }

        let cached = self.repo.get(&normalized).await.ok().flatten();
        if !force_refresh {
            if let Some(ref meta) = cached {
                if is_cache_fresh(&meta.fetched_at) {
                    return Some(meta.clone());
                }
            }
        }

        let Some((owner, repo_name)) = extract_github_owner_repo(repo_url) else {
            return cached;
        };

        let fetched = if self.is_online {
            self.fetch_github_metadata(&owner, &repo_name, github_token).await
        } else {
            None
        };
        match fetched {
            Some(meta) => {
                if let Err(err) = self.repo.upsert(&normalized, &meta).await {
                    app_logger::warn(
                        "UpstreamEnrichmentService::enrich_repo",
                        &format!("failed caching upstream metadata for {}: {}", normalized, err),
                    );
                }
                Some(meta)
            }
            None => cached.or_else(|| Some(minimal_fallback_metadata(&owner, &repo_name))),
        }
    }

    async fn fetch_github_metadata(
        &self,
        owner: &str,
        repo_name: &str,
        github_token: Option<&str>,
    ) -> Option<UpstreamProjectMetadata> {
        let repo_resp = self
            .gh_get(
                &format!("https://api.github.com/repos/{}/{}", owner, repo_name),
                github_token,
                None,
            )
            .await?;
        if !repo_resp.status().is_success() {
            app_logger::warn(
                "UpstreamEnrichmentService::fetch_github_metadata",
                &format!(
                    "GitHub repo {}/{} returned HTTP {}",
                    owner,
                    repo_name,
                    repo_resp.status()
                ),
            );
            return None;
        }
        let repo_data = repo_resp.json::<GhRepoResponse>().await.ok()?;
        let branch = repo_data
            .default_branch
            .clone()
            .filter(|b| !b.trim().is_empty())
            .unwrap_or_else(|| "main".to_string());
        let actual_owner = repo_data
            .owner
            .as_ref()
            .map(|o| o.login.clone())
            .unwrap_or_else(|| owner.to_string());
        let owner_type = repo_data
            .owner
            .as_ref()
            .and_then(|o| o.account_type.clone())
            .unwrap_or_else(|| "User".to_string());

        let (release_tag, author, contributors, funding_links, readme_raw_html) = tokio::join!(
            self.fetch_latest_release_tag(&actual_owner, repo_name, github_token),
            self.fetch_owner_profile(&actual_owner, &owner_type, repo_data.owner.as_ref(), github_token),
            self.fetch_contributors(&actual_owner, repo_name, github_token),
            self.fetch_funding_links(&actual_owner, repo_name, &branch),
            self.fetch_readme_html(&actual_owner, repo_name, &branch, github_token),
        );

        let mut author = author;
        // For organization repos with no social links of their own, optionally enrich with the
        // lead human maintainer's public social links so creators still get direct credit.
        if owner_type.eq_ignore_ascii_case("Organization") {
            if let Some(lead) = contributors.first() {
                if let Some(ref mut auth) = author {
                    if auth.social_links.is_empty() {
                        let lead_socials = self
                            .fetch_user_social_accounts(&lead.login, github_token)
                            .await;
                        for link in lead_socials {
                            if !auth.social_links.iter().any(|l| l.url == link.url) {
                                auth.social_links.push(link);
                            }
                        }
                    }
                }
            }
        }

        let homepage = repo_data
            .homepage
            .as_deref()
            .map(str::trim)
            .filter(|h| !h.is_empty())
            .and_then(normalize_safe_http_url);

        let homepage_embeddable = match homepage.as_deref() {
            Some(url) => self.check_homepage_embeddable(url).await,
            None => false,
        };

        let sanitized_readme = readme_raw_html.as_deref().map(|raw| {
            sanitize_readme_html(raw, &actual_owner, repo_name, &branch)
        });
        let community_links = extract_community_links(
            readme_raw_html.as_deref().unwrap_or(""),
            homepage.as_deref(),
        );

        let license_spdx = repo_data
            .license
            .and_then(|l| l.spdx_id)
            .filter(|s| !s.trim().is_empty() && s != "NOASSERTION");

        Some(UpstreamProjectMetadata {
            full_name: repo_data.full_name,
            html_url: repo_data.html_url,
            description: repo_data
                .description
                .map(|d| repo_description(&d))
                .filter(|d| !d.is_empty()),
            homepage,
            homepage_embeddable,
            language: repo_data.language.filter(|l| !l.trim().is_empty()),
            topics: repo_data.topics.into_iter().take(10).collect(),
            license_spdx,
            stars: repo_data.stargazers_count.unwrap_or(0),
            forks: repo_data.forks_count.unwrap_or(0),
            default_branch: branch,
            latest_release_tag: release_tag,
            opengraph_image_url: Some(format!(
                "https://opengraph.githubassets.com/1/{}/{}",
                actual_owner, repo_name
            )),
            author,
            contributors,
            funding_links,
            community_links,
            readme_html: sanitized_readme.filter(|h| !h.trim().is_empty()),
            fetched_at: Utc::now().to_rfc3339(),
        })
    }

    async fn gh_get(
        &self,
        url: &str,
        github_token: Option<&str>,
        accept: Option<&str>,
    ) -> Option<reqwest::Response> {
        let mut req = self.http.get(url);
        if let Some(tok) = github_token.map(str::trim).filter(|t| !t.is_empty()) {
            req = req.bearer_auth(tok);
        }
        req = req.header(
            "Accept",
            accept.unwrap_or("application/vnd.github+json"),
        );
        req.send().await.ok()
    }

    async fn fetch_latest_release_tag(
        &self,
        owner: &str,
        repo: &str,
        github_token: Option<&str>,
    ) -> Option<String> {
        let resp = self
            .gh_get(
                &format!("https://api.github.com/repos/{}/{}/releases/latest", owner, repo),
                github_token,
                None,
            )
            .await?;
        if !resp.status().is_success() {
            return None;
        }
        resp.json::<GhReleaseResponse>()
            .await
            .ok()
            .map(|r| r.tag_name)
            .filter(|t| !t.trim().is_empty())
    }

    async fn fetch_owner_profile(
        &self,
        owner: &str,
        owner_type: &str,
        owner_stub: Option<&GhOwnerStub>,
        github_token: Option<&str>,
    ) -> Option<UpstreamAuthor> {
        let is_org = owner_type.eq_ignore_ascii_case("Organization");
        let profile_url = if is_org {
            format!("https://api.github.com/orgs/{}", owner)
        } else {
            format!("https://api.github.com/users/{}", owner)
        };

        let profile = match self.gh_get(&profile_url, github_token, None).await {
            Some(r) if r.status().is_success() => r.json::<GhProfileResponse>().await.ok(),
            _ => None,
        };

        let mut social_links = if is_org {
            Vec::new()
        } else {
            self.fetch_user_social_accounts(owner, github_token).await
        };

        let blog = profile
            .as_ref()
            .and_then(|p| p.blog.as_deref())
            .and_then(normalize_safe_http_url);
        let twitter = profile
            .as_ref()
            .and_then(|p| p.twitter_username.as_deref())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| s.trim_start_matches('@').to_string());

        if let Some(ref blog_url) = blog {
            if !social_links.iter().any(|l| l.url == *blog_url) {
                social_links.insert(
                    0,
                    UpstreamSocialLink {
                        provider: "website".to_string(),
                        label: "Website".to_string(),
                        url: blog_url.clone(),
                    },
                );
            }
        }
        if let Some(ref handle) = twitter {
            let x_url = format!("https://x.com/{}", handle);
            if !social_links
                .iter()
                .any(|l| l.provider == "twitter" || l.url.contains("x.com/") || l.url.contains("twitter.com/"))
            {
                social_links.push(UpstreamSocialLink {
                    provider: "twitter".to_string(),
                    label: format!("@{}", handle),
                    url: x_url,
                });
            }
        }

        let login = profile
            .as_ref()
            .map(|p| p.login.clone())
            .or_else(|| owner_stub.map(|o| o.login.clone()))
            .unwrap_or_else(|| owner.to_string());
        let html_url = profile
            .as_ref()
            .and_then(|p| p.html_url.clone())
            .or_else(|| owner_stub.and_then(|o| o.html_url.clone()))
            .unwrap_or_else(|| format!("https://github.com/{}", login));
        let avatar_url = profile
            .as_ref()
            .and_then(|p| p.avatar_url.clone())
            .or_else(|| owner_stub.and_then(|o| o.avatar_url.clone()));

        Some(UpstreamAuthor {
            login,
            name: profile
                .as_ref()
                .and_then(|p| p.name.clone())
                .filter(|s| !s.trim().is_empty()),
            account_type: owner_type.to_string(),
            avatar_url,
            html_url,
            bio: profile
                .as_ref()
                .and_then(|p| p.bio.clone().or_else(|| p.description.clone()))
                .filter(|s| !s.trim().is_empty()),
            blog,
            location: profile
                .as_ref()
                .and_then(|p| p.location.clone())
                .filter(|s| !s.trim().is_empty()),
            company: profile
                .as_ref()
                .and_then(|p| p.company.clone())
                .filter(|s| !s.trim().is_empty()),
            twitter_username: twitter,
            social_links,
        })
    }

    async fn fetch_user_social_accounts(
        &self,
        login: &str,
        github_token: Option<&str>,
    ) -> Vec<UpstreamSocialLink> {
        let Some(resp) = self
            .gh_get(
                &format!("https://api.github.com/users/{}/social_accounts", login),
                github_token,
                None,
            )
            .await
        else {
            return Vec::new();
        };
        if !resp.status().is_success() {
            return Vec::new();
        }
        let Ok(items) = resp.json::<Vec<GhSocialAccount>>().await else {
            return Vec::new();
        };
        let mut links = Vec::new();
        for item in items {
            let Some(url) = normalize_safe_http_url(&item.url) else {
                continue;
            };
            let (provider, label) = classify_social_link(&item.provider, &url);
            if !links.iter().any(|l: &UpstreamSocialLink| l.url == url) {
                links.push(UpstreamSocialLink {
                    provider,
                    label,
                    url,
                });
            }
        }
        links
    }

    async fn fetch_contributors(
        &self,
        owner: &str,
        repo: &str,
        github_token: Option<&str>,
    ) -> Vec<UpstreamContributor> {
        let Some(resp) = self
            .gh_get(
                &format!(
                    "https://api.github.com/repos/{}/{}/contributors?per_page=8",
                    owner, repo
                ),
                github_token,
                None,
            )
            .await
        else {
            return Vec::new();
        };
        if !resp.status().is_success() {
            return Vec::new();
        }
        let Ok(items) = resp.json::<Vec<GhContributor>>().await else {
            return Vec::new();
        };
        items
            .into_iter()
            .filter(|c| {
                !c.account_type
                    .as_deref()
                    .is_some_and(|t| t.eq_ignore_ascii_case("Bot"))
                    && !c.login.to_ascii_lowercase().ends_with("[bot]")
            })
            .take(8)
            .map(|c| UpstreamContributor {
                profile_url: c
                    .html_url
                    .unwrap_or_else(|| format!("https://github.com/{}", c.login)),
                login: c.login,
                avatar_url: c.avatar_url,
                contributions: c.contributions.unwrap_or(0),
            })
            .collect()
    }

    async fn fetch_funding_links(
        &self,
        owner: &str,
        repo: &str,
        branch: &str,
    ) -> Vec<UpstreamFundingLink> {
        let urls = [
            format!(
                "https://raw.githubusercontent.com/{}/{}/{}/.github/FUNDING.yml",
                owner, repo, branch
            ),
            format!(
                "https://raw.githubusercontent.com/{}/.github/main/.github/FUNDING.yml",
                owner
            ),
        ];
        for url in urls {
            if let Ok(resp) = self.http.get(&url).send().await {
                if resp.status().is_success() {
                    if let Ok(body) = resp.text().await {
                        let parsed = parse_funding_yml(&body);
                        if !parsed.is_empty() {
                            return parsed;
                        }
                    }
                }
            }
        }
        Vec::new()
    }

    async fn fetch_readme_html(
        &self,
        owner: &str,
        repo: &str,
        branch: &str,
        github_token: Option<&str>,
    ) -> Option<String> {
        if let Some(resp) = self
            .gh_get(
                &format!("https://api.github.com/repos/{}/{}/readme", owner, repo),
                github_token,
                Some("application/vnd.github.html+json"),
            )
            .await
        {
            if resp.status().is_success() {
                if let Ok(body) = resp.text().await {
                    if !body.trim().is_empty() {
                        return Some(body);
                    }
                }
            }
        }

        // Fallback to raw README.md when GitHub API HTML rendering is unavailable
        let raw_url = format!(
            "https://raw.githubusercontent.com/{}/{}/{}/README.md",
            owner, repo, branch
        );
        if let Ok(resp) = self.http.get(&raw_url).send().await {
            if resp.status().is_success() {
                if let Ok(md) = resp.text().await {
                    if !md.trim().is_empty() {
                        return Some(markdown_to_basic_html(&md));
                    }
                }
            }
        }
        None
    }

    async fn check_homepage_embeddable(&self, url: &str) -> bool {
        let Some((host, port)) = parse_public_https_host_port(url) else {
            return false;
        };

        let resolved: Vec<SocketAddr> = match tokio::time::timeout(
            Duration::from_secs(2),
            tokio::net::lookup_host((host.as_str(), port)),
        )
        .await
        {
            Ok(Ok(addrs)) => addrs.collect(),
            _ => return false,
        };

        if resolved.is_empty() || !resolved.iter().all(|addr| is_public_ip(addr.ip())) {
            return false;
        }

        // Pin to the validated public IPs and disable automatic redirects to prevent both
        // DNS rebinding and SSRF via HTTP redirect to internal/loopback/metadata services.
        let Ok(client) = Client::builder()
            .timeout(Duration::from_secs(3))
            .redirect(redirect::Policy::none())
            .user_agent("Recompilerr/1.0 (+https://github.com/jazacar/recompilerr)")
            .resolve_to_addrs(&host, &resolved)
            .build()
        else {
            return false;
        };

        let resp = match tokio::time::timeout(Duration::from_secs(3), client.head(url).send()).await
        {
            Ok(Ok(r)) if r.status().is_success() => r,
            _ => return false,
        };

        if let Some(xfo) = resp
            .headers()
            .get("x-frame-options")
            .and_then(|v| v.to_str().ok())
        {
            let low = xfo.to_ascii_lowercase();
            if low.contains("deny") || low.contains("sameorigin") {
                return false;
            }
        }
        if let Some(csp) = resp
            .headers()
            .get("content-security-policy")
            .and_then(|v| v.to_str().ok())
        {
            let low = csp.to_ascii_lowercase();
            if let Some(idx) = low.find("frame-ancestors") {
                let directive = low[idx..].split(';').next().unwrap_or("");
                if directive.contains("'none'")
                    || directive.contains("'self'")
                    || !directive.contains('*')
                {
                    return false;
                }
            }
        }
        true
    }
}

/// Returns `true` only for globally routable public IPv4/IPv6 addresses.
/// Rejects loopback, RFC1918 private, link-local (including cloud metadata 169.254.169.254),
/// CGNAT (100.64.0.0/10), IPv6 ULA (`fc00::/7`), multicast, broadcast, and unspecified ranges.
pub fn is_public_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_public_ipv4(v4),
        IpAddr::V6(v6) => is_public_ipv6(v6),
    }
}

fn is_public_ipv4(v4: Ipv4Addr) -> bool {
    let [a, b, _, _] = v4.octets();
    let is_cgnat = a == 100 && (64..=127).contains(&b);
    let is_benchmark = a == 198 && (18..=19).contains(&b);
    let is_reserved = a >= 240;
    !(v4.is_private()
        || v4.is_loopback()
        || v4.is_link_local()
        || v4.is_broadcast()
        || v4.is_documentation()
        || v4.is_multicast()
        || v4.is_unspecified()
        || a == 0
        || is_cgnat
        || is_benchmark
        || is_reserved)
}

fn is_public_ipv6(v6: Ipv6Addr) -> bool {
    if let Some(mapped) = v6.to_ipv4_mapped() {
        return is_public_ipv4(mapped);
    }
    let seg0 = v6.segments()[0];
    let is_ula = (seg0 & 0xfe00) == 0xfc00;
    let is_link_local = (seg0 & 0xffc0) == 0xfe80;
    let is_site_local = (seg0 & 0xffc0) == 0xfec0;
    let is_doc = seg0 == 0x2001 && v6.segments()[1] == 0x0db8;
    !(v6.is_loopback()
        || v6.is_unspecified()
        || v6.is_multicast()
        || is_ula
        || is_link_local
        || is_site_local
        || is_doc)
}

/// Validates an external `https://` homepage URL before framing checks, returning `(host, port)`
/// if it is eligible for public DNS resolution and framing verification.
pub fn parse_public_https_host_port(url: &str) -> Option<(String, u16)> {
    let rest = url.strip_prefix("https://")?;
    let authority = rest.split(['/', '?', '#']).next()?;
    if authority.is_empty() || authority.contains('@') {
        return None;
    }

    let (raw_host, port) = if let Some(bracketed) = authority.strip_prefix('[') {
        let (addr, tail) = bracketed.split_once(']')?;
        let port = if let Some(p) = tail.strip_prefix(':') {
            p.parse::<u16>().ok()?
        } else if tail.is_empty() {
            443
        } else {
            return None;
        };
        (addr, port)
    } else if let Some((h, p)) = authority.rsplit_once(':') {
        if h.contains(':') {
            return None;
        }
        (h, p.parse::<u16>().ok()?)
    } else {
        (authority, 443)
    };

    let host = raw_host.trim().trim_end_matches('.').to_ascii_lowercase();
    if host.is_empty()
        || host == "localhost"
        || host.ends_with(".localhost")
        || host.ends_with(".local")
        || host.ends_with(".internal")
    {
        return None;
    }

    if let Ok(ip) = host.parse::<IpAddr>() {
        if !is_public_ip(ip) {
            return None;
        }
    }

    let blocked_hosts = [
        "github.com",
        "gitlab.com",
        "codeberg.org",
        "x.com",
        "twitter.com",
        "discord.gg",
        "discord.com",
        "youtube.com",
        "youtu.be",
        "reddit.com",
    ];
    if blocked_hosts
        .iter()
        .any(|b| host == *b || host.ends_with(&format!(".{}", b)))
    {
        return None;
    }

    Some((host, port))
}

fn is_cache_fresh(fetched_at: &str) -> bool {
    DateTime::parse_from_rfc3339(fetched_at)
        .ok()
        .is_some_and(|dt| (Utc::now() - dt.with_timezone(&Utc)).num_seconds() < CACHE_TTL_SECS)
}

pub fn extract_github_owner_repo(url: &str) -> Option<(String, String)> {
    let trimmed = url.trim().trim_end_matches('/').trim_end_matches(".git");
    let lower = trimmed.to_ascii_lowercase();
    let idx = lower.find("github.com/")?;
    let rest = &trimmed[idx + "github.com/".len()..];
    let mut parts = rest.split(['/', '?', '#']);
    let owner = parts.next()?.trim();
    let repo = parts.next()?.trim();
    if owner.is_empty() || repo.is_empty() {
        return None;
    }
    Some((owner.to_string(), repo.to_string()))
}

fn minimal_fallback_metadata(owner: &str, repo: &str) -> UpstreamProjectMetadata {
    let full_name = format!("{}/{}", owner, repo);
    let html_url = format!("https://github.com/{}", full_name);
    UpstreamProjectMetadata {
        full_name,
        html_url,
        description: None,
        homepage: None,
        homepage_embeddable: false,
        language: None,
        topics: Vec::new(),
        license_spdx: None,
        stars: 0,
        forks: 0,
        default_branch: "main".to_string(),
        latest_release_tag: None,
        opengraph_image_url: Some(format!(
            "https://opengraph.githubassets.com/1/{}/{}",
            owner, repo
        )),
        author: Some(UpstreamAuthor {
            login: owner.to_string(),
            name: None,
            account_type: "User".to_string(),
            avatar_url: Some(format!("https://github.com/{}.png", owner)),
            html_url: format!("https://github.com/{}", owner),
            bio: None,
            blog: None,
            location: None,
            company: None,
            twitter_username: None,
            social_links: Vec::new(),
        }),
        contributors: Vec::new(),
        funding_links: Vec::new(),
        community_links: Vec::new(),
        readme_html: None,
        fetched_at: Utc::now().to_rfc3339(),
    }
}

pub fn build_simulated_upstream_metadata(
    repo_name: &str,
    repo_url: &str,
    game_title: &str,
) -> UpstreamProjectMetadata {
    let (owner, repo) = extract_github_owner_repo(repo_url)
        .unwrap_or_else(|| ("nx-static".to_string(), repo_name.to_string()));
    UpstreamProjectMetadata {
        full_name: repo_name.to_string(),
        html_url: repo_url.to_string(),
        description: Some(format!(
            "Community static recompilation and native PC port for {}.",
            game_title
        )),
        homepage: None,
        homepage_embeddable: false,
        language: Some("C++".to_string()),
        topics: vec![
            "static-recompilation".to_string(),
            "vulkan".to_string(),
            "sdl3".to_string(),
            "portable".to_string(),
        ],
        license_spdx: Some("MIT".to_string()),
        stars: 1420,
        forks: 118,
        default_branch: "main".to_string(),
        latest_release_tag: Some("v1.0.0".to_string()),
        opengraph_image_url: Some(format!(
            "https://opengraph.githubassets.com/1/{}/{}",
            owner, repo
        )),
        author: Some(UpstreamAuthor {
            login: owner.clone(),
            name: Some("NX Static Recomp Contributors".to_string()),
            account_type: "Organization".to_string(),
            avatar_url: Some(format!("https://github.com/{}.png", owner)),
            html_url: format!("https://github.com/{}", owner),
            bio: Some("Open-source static recompilation collective building native PC ports.".to_string()),
            blog: Some("https://github.com".to_string()),
            location: None,
            company: None,
            twitter_username: None,
            social_links: vec![UpstreamSocialLink {
                provider: "website".to_string(),
                label: "Project Site".to_string(),
                url: repo_url.to_string(),
            }],
        }),
        contributors: vec![UpstreamContributor {
            login: owner.clone(),
            avatar_url: Some(format!("https://github.com/{}.png", owner)),
            profile_url: format!("https://github.com/{}", owner),
            contributions: 142,
        }],
        funding_links: vec![UpstreamFundingLink {
            platform: "github".to_string(),
            label: format!("GitHub Sponsors (@{})", owner),
            url: format!("https://github.com/sponsors/{}", owner),
        }],
        community_links: Vec::new(),
        readme_html: Some(format!(
            "<h1>{}</h1><p>Native static recompilation for <strong>{}</strong> with unlocked framerate, Vulkan shaders, and portable saves.</p><h2>Features</h2><ul><li>Native 60 FPS unlocked frame pacing</li><li>Vulkan &amp; SDL3 rendering backend</li><li>Controller &amp; Steam Deck ergonomic support</li></ul>",
            escape_html(repo_name),
            escape_html(game_title),
        )),
        fetched_at: Utc::now().to_rfc3339(),
    }
}

fn normalize_safe_http_url(raw: &str) -> Option<String> {
    let trimmed = raw.trim().trim_matches('"').trim_matches('\'');
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.starts_with("https://") || trimmed.starts_with("http://") {
        return Some(trimmed.to_string());
    }
    if !trimmed.contains("://") && trimmed.contains('.') && !trimmed.contains(char::is_whitespace) {
        return Some(format!("https://{}", trimmed));
    }
    None
}

fn classify_social_link(provider_hint: &str, url: &str) -> (String, String) {
    let low_hint = provider_hint.trim().to_ascii_lowercase();
    let low_url = url.to_ascii_lowercase();
    if low_hint == "twitter" || low_url.contains("twitter.com/") || low_url.contains("x.com/") {
        ("twitter".to_string(), "X / Twitter".to_string())
    } else if low_hint == "youtube" || low_url.contains("youtube.com/") || low_url.contains("youtu.be/") {
        ("youtube".to_string(), "YouTube".to_string())
    } else if low_hint == "bluesky" || low_url.contains("bsky.app/") {
        ("bluesky".to_string(), "Bluesky".to_string())
    } else if low_hint == "mastodon" || low_url.contains("mastodon.") || low_url.contains("/@") {
        ("mastodon".to_string(), "Mastodon".to_string())
    } else if low_hint == "twitch" || low_url.contains("twitch.tv/") {
        ("twitch".to_string(), "Twitch".to_string())
    } else if low_hint == "reddit" || low_url.contains("reddit.com/") {
        ("reddit".to_string(), "Reddit".to_string())
    } else if low_hint == "linkedin" || low_url.contains("linkedin.com/") {
        ("linkedin".to_string(), "LinkedIn".to_string())
    } else if low_hint == "instagram" || low_url.contains("instagram.com/") {
        ("instagram".to_string(), "Instagram".to_string())
    } else if low_url.contains("discord.gg/") || low_url.contains("discord.com/invite/") {
        ("discord".to_string(), "Discord".to_string())
    } else {
        ("website".to_string(), "Website".to_string())
    }
}

pub fn parse_funding_yml(raw: &str) -> Vec<UpstreamFundingLink> {
    let mut links: Vec<UpstreamFundingLink> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    let mut active_key: Option<String> = None;

    let mut push_value = |platform: &str, val: &str| {
        let cleaned = val
            .trim()
            .trim_matches('"')
            .trim_matches('\'')
            .trim_start_matches('@')
            .trim();
        if cleaned.is_empty() {
            return;
        }
        let link = match platform {
            "github" => Some(UpstreamFundingLink {
                platform: "github".to_string(),
                label: format!("GitHub Sponsors (@{})", cleaned),
                url: format!("https://github.com/sponsors/{}", cleaned),
            }),
            "patreon" => Some(UpstreamFundingLink {
                platform: "patreon".to_string(),
                label: "Patreon".to_string(),
                url: format!("https://www.patreon.com/{}", cleaned),
            }),
            "ko_fi" => Some(UpstreamFundingLink {
                platform: "ko_fi".to_string(),
                label: "Ko-fi".to_string(),
                url: format!("https://ko-fi.com/{}", cleaned),
            }),
            "buy_me_a_coffee" => Some(UpstreamFundingLink {
                platform: "buy_me_a_coffee".to_string(),
                label: "Buy Me a Coffee".to_string(),
                url: format!("https://www.buymeacoffee.com/{}", cleaned),
            }),
            "open_collective" => Some(UpstreamFundingLink {
                platform: "open_collective".to_string(),
                label: "Open Collective".to_string(),
                url: format!("https://opencollective.com/{}", cleaned),
            }),
            "liberapay" => Some(UpstreamFundingLink {
                platform: "liberapay".to_string(),
                label: "Liberapay".to_string(),
                url: format!("https://liberapay.com/{}", cleaned),
            }),
            "polar" => Some(UpstreamFundingLink {
                platform: "polar".to_string(),
                label: "Polar".to_string(),
                url: format!("https://polar.sh/{}", cleaned),
            }),
            "thanks_dev" => Some(UpstreamFundingLink {
                platform: "thanks_dev".to_string(),
                label: "thanks.dev".to_string(),
                url: format!("https://thanks.dev/u/gh/{}", cleaned),
            }),
            "custom" => normalize_safe_http_url(cleaned).map(|url| UpstreamFundingLink {
                platform: "custom".to_string(),
                label: "Sponsor".to_string(),
                url,
            }),
            _ => None,
        };
        if let Some(l) = link {
            if seen.insert(l.url.clone()) {
                links.push(l);
            }
        }
    };

    for raw_line in raw.lines() {
        let line = raw_line.split('#').next().unwrap_or("").trim_end();
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some(item) = trimmed.strip_prefix("- ") {
            if let Some(ref key) = active_key {
                push_value(key, item);
            }
            continue;
        }
        if let Some((k, v)) = trimmed.split_once(':') {
            let key = k.trim().to_ascii_lowercase();
            let val = v.trim();
            active_key = Some(key.clone());
            if val.is_empty() {
                continue;
            }
            if val.starts_with('[') && val.ends_with(']') {
                for item in val[1..val.len() - 1].split(',') {
                    push_value(&key, item);
                }
            } else {
                push_value(&key, val);
            }
        }
    }

    links
}

pub fn extract_community_links(readme: &str, homepage: Option<&str>) -> Vec<UpstreamSocialLink> {
    let mut links: Vec<UpstreamSocialLink> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();

    if let Some(hp) = homepage.and_then(normalize_safe_http_url) {
        if seen.insert(hp.clone()) {
            links.push(UpstreamSocialLink {
                provider: "website".to_string(),
                label: "Project Homepage".to_string(),
                url: hp,
            });
        }
    }

    for token in readme.split(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '<' | '>' | '(' | ')' | '[' | ']')) {
        let clean = token.trim_end_matches(['.', ',', ';', ':']);
        let low = clean.to_ascii_lowercase();
        if (low.starts_with("https://discord.gg/")
            || low.starts_with("https://discord.com/invite/"))
            && clean.len() > "https://discord.gg/".len()
            && seen.insert(clean.to_string())
        {
            links.push(UpstreamSocialLink {
                provider: "discord".to_string(),
                label: "Discord".to_string(),
                url: clean.to_string(),
            });
        }
    }

    links.truncate(4);
    links
}

/// Strictly sanitizes README HTML:
/// - Drops `<script>`, `<style>`, `<iframe>`, `<object>`, `<embed>`, `<svg>`, `<math>`, `<form>`
///   along with their content.
/// - Allows only a safe subset of structural/formatting HTML tags and attributes.
/// - Rewrites relative `href`/`src` links to GitHub / `raw.githubusercontent.com`.
/// - Strips all `on*` event handlers, `style`, and unsafe URL schemes (`javascript:`, `data:`).
pub fn sanitize_readme_html(html: &str, owner: &str, repo: &str, branch: &str) -> String {
    const ALLOWED_TAGS: &[&str] = &[
        "h1", "h2", "h3", "h4", "h5", "h6", "p", "br", "hr", "ul", "ol", "li", "blockquote",
        "pre", "code", "strong", "b", "em", "i", "del", "s", "a", "img", "table", "thead",
        "tbody", "tr", "th", "td", "details", "summary", "div", "span", "kbd", "sup", "sub",
    ];
    const DROP_BODY_TAGS: &[&str] = &[
        "script", "style", "iframe", "object", "embed", "svg", "math", "form", "noscript",
    ];
    const VOID_TAGS: &[&str] = &["br", "hr", "img"];

    let mut out = String::with_capacity(html.len().min(MAX_README_HTML_CHARS));
    let bytes = html.as_bytes();
    let mut i = 0usize;
    let mut drop_tag: Option<String> = None;

    while i < bytes.len() && out.len() < MAX_README_HTML_CHARS {
        if bytes[i] != b'<' {
            let next = html[i..].find('<').map(|p| i + p).unwrap_or(bytes.len());
            if drop_tag.is_none() {
                out.push_str(&html[i..next]);
            }
            i = next;
            continue;
        }

        // HTML comment <!-- ... -->
        if html[i..].starts_with("<!--") {
            if let Some(end) = html[i + 4..].find("-->") {
                i = i + 4 + end + 3;
            } else {
                break;
            }
            continue;
        }

        let Some(rel_end) = html[i..].find('>') else {
            break;
        };
        let raw_tag = &html[i + 1..i + rel_end];
        i = i + rel_end + 1;

        let trimmed = raw_tag.trim();
        if trimmed.is_empty() || trimmed.starts_with('!') || trimmed.starts_with('?') {
            continue;
        }

        let is_closing = trimmed.starts_with('/');
        let tag_body = if is_closing {
            trimmed[1..].trim()
        } else {
            trimmed.trim_end_matches('/').trim()
        };
        let tag_name = tag_body
            .split(|c: char| c.is_whitespace() || c == '/')
            .next()
            .unwrap_or("")
            .to_ascii_lowercase();
        if tag_name.is_empty() {
            continue;
        }

        if let Some(ref dropping) = drop_tag {
            if is_closing && *dropping == tag_name {
                drop_tag = None;
            }
            continue;
        }

        if !is_closing && DROP_BODY_TAGS.contains(&tag_name.as_str()) {
            let self_closing = trimmed.ends_with('/');
            if !self_closing {
                drop_tag = Some(tag_name);
            }
            continue;
        }

        if !ALLOWED_TAGS.contains(&tag_name.as_str()) {
            continue;
        }

        if is_closing {
            if !VOID_TAGS.contains(&tag_name.as_str()) {
                out.push_str("</");
                out.push_str(&tag_name);
                out.push('>');
            }
            continue;
        }

        let attrs_raw = tag_body[tag_name.len()..].trim();
        let attrs = parse_html_attributes(attrs_raw);
        out.push('<');
        out.push_str(&tag_name);

        let mut is_external_link = false;
        for (k, v) in attrs {
            let key = k.to_ascii_lowercase();
            if key.starts_with("on") || key == "style" || key == "srcdoc" {
                continue;
            }
            match (tag_name.as_str(), key.as_str()) {
                ("a", "href") => {
                    if let Some(rewritten) = rewrite_readme_href(&v, owner, repo, branch) {
                        is_external_link = rewritten.starts_with("http://")
                            || rewritten.starts_with("https://");
                        out.push_str(" href=\"");
                        out.push_str(&escape_html(&rewritten));
                        out.push('"');
                    }
                }
                ("img", "src") => {
                    if let Some(rewritten) = rewrite_readme_src(&v, owner, repo, branch) {
                        out.push_str(" src=\"");
                        out.push_str(&escape_html(&rewritten));
                        out.push('"');
                    }
                }
                ("img", "alt" | "title" | "width" | "height")
                | ("a", "title")
                | ("th" | "td", "align" | "colspan" | "rowspan")
                | ("p" | "div" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6", "align") => {
                    if !v.is_empty() && v.len() <= 300 {
                        out.push(' ');
                        out.push_str(&key);
                        out.push_str("=\"");
                        out.push_str(&escape_html(&v));
                        out.push('"');
                    }
                }
                ("details", "open") => {
                    out.push_str(" open");
                }
                _ => {}
            }
        }

        if tag_name == "a" && is_external_link {
            out.push_str(" target=\"_blank\" rel=\"noopener noreferrer\"");
        } else if tag_name == "img" {
            out.push_str(" loading=\"lazy\"");
        }

        out.push('>');
    }

    out
}

fn parse_html_attributes(input: &str) -> Vec<(String, String)> {
    let mut attrs = Vec::new();
    let chars: Vec<char> = input.chars().collect();
    let mut i = 0usize;
    while i < chars.len() {
        while i < chars.len() && (chars[i].is_whitespace() || chars[i] == '/') {
            i += 1;
        }
        if i >= chars.len() {
            break;
        }
        let name_start = i;
        while i < chars.len() && !chars[i].is_whitespace() && chars[i] != '=' && chars[i] != '/' {
            i += 1;
        }
        let name: String = chars[name_start..i].iter().collect();
        while i < chars.len() && chars[i].is_whitespace() {
            i += 1;
        }
        let mut value = String::new();
        if i < chars.len() && chars[i] == '=' {
            i += 1;
            while i < chars.len() && chars[i].is_whitespace() {
                i += 1;
            }
            if i < chars.len() && (chars[i] == '"' || chars[i] == '\'') {
                let quote = chars[i];
                i += 1;
                let val_start = i;
                while i < chars.len() && chars[i] != quote {
                    i += 1;
                }
                value = chars[val_start..i].iter().collect();
                if i < chars.len() {
                    i += 1;
                }
            } else {
                let val_start = i;
                while i < chars.len() && !chars[i].is_whitespace() {
                    i += 1;
                }
                value = chars[val_start..i].iter().collect();
            }
        }
        if !name.is_empty() {
            attrs.push((name, value));
        }
    }
    attrs
}

fn rewrite_readme_href(raw: &str, owner: &str, repo: &str, branch: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let low = trimmed.to_ascii_lowercase();
    if low.starts_with("javascript:")
        || low.starts_with("vbscript:")
        || low.starts_with("data:")
    {
        return None;
    }
    if low.starts_with("https://") || low.starts_with("http://") || trimmed.starts_with('#') {
        return Some(trimmed.to_string());
    }
    let rel = trimmed.trim_start_matches("./").trim_start_matches('/');
    Some(format!(
        "https://github.com/{}/{}/blob/{}/{}",
        owner, repo, branch, rel
    ))
}

fn rewrite_readme_src(raw: &str, owner: &str, repo: &str, branch: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let low = trimmed.to_ascii_lowercase();
    if low.starts_with("javascript:")
        || low.starts_with("vbscript:")
        || low.starts_with("data:")
    {
        return None;
    }
    if low.starts_with("https://") || low.starts_with("http://") {
        return Some(trimmed.to_string());
    }
    let rel = trimmed.trim_start_matches("./").trim_start_matches('/');
    Some(format!(
        "https://raw.githubusercontent.com/{}/{}/{}/{}",
        owner, repo, branch, rel
    ))
}

fn escape_html(input: &str) -> String {
    input
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn markdown_to_basic_html(md: &str) -> String {
    let mut out = String::new();
    let mut in_code = false;
    let mut in_list = false;

    for line in md.lines().take(250) {
        let trimmed = line.trim();
        if trimmed.starts_with("```") {
            if in_list {
                out.push_str("</ul>");
                in_list = false;
            }
            if in_code {
                out.push_str("</code></pre>");
            } else {
                out.push_str("<pre><code>");
            }
            in_code = !in_code;
            continue;
        }
        if in_code {
            out.push_str(&escape_html(line));
            out.push('\n');
            continue;
        }
        if trimmed.is_empty() {
            if in_list {
                out.push_str("</ul>");
                in_list = false;
            }
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix("### ") {
            if in_list {
                out.push_str("</ul>");
                in_list = false;
            }
            out.push_str(&format!("<h3>{}</h3>", escape_html(rest)));
        } else if let Some(rest) = trimmed.strip_prefix("## ") {
            if in_list {
                out.push_str("</ul>");
                in_list = false;
            }
            out.push_str(&format!("<h2>{}</h2>", escape_html(rest)));
        } else if let Some(rest) = trimmed.strip_prefix("# ") {
            if in_list {
                out.push_str("</ul>");
                in_list = false;
            }
            out.push_str(&format!("<h1>{}</h1>", escape_html(rest)));
        } else if let Some(rest) = trimmed.strip_prefix("- ").or_else(|| trimmed.strip_prefix("* "))
        {
            if !in_list {
                out.push_str("<ul>");
                in_list = true;
            }
            out.push_str(&format!("<li>{}</li>", escape_html(rest)));
        } else {
            if in_list {
                out.push_str("</ul>");
                in_list = false;
            }
            out.push_str(&format!("<p>{}</p>", escape_html(trimmed)));
        }
    }
    if in_list {
        out.push_str("</ul>");
    }
    if in_code {
        out.push_str("</code></pre>");
    }
    out
}

#[derive(Debug, Deserialize)]
struct GhRepoResponse {
    full_name: String,
    html_url: String,
    description: Option<String>,
    homepage: Option<String>,
    language: Option<String>,
    #[serde(default)]
    topics: Vec<String>,
    license: Option<GhLicense>,
    stargazers_count: Option<u64>,
    forks_count: Option<u64>,
    default_branch: Option<String>,
    owner: Option<GhOwnerStub>,
}

#[derive(Debug, Deserialize)]
struct GhLicense {
    spdx_id: Option<String>,
}

#[derive(Debug, Deserialize)]
struct GhOwnerStub {
    login: String,
    #[serde(rename = "type")]
    account_type: Option<String>,
    avatar_url: Option<String>,
    html_url: Option<String>,
}

#[derive(Debug, Deserialize)]
struct GhReleaseResponse {
    tag_name: String,
}

#[derive(Debug, Deserialize)]
struct GhProfileResponse {
    login: String,
    name: Option<String>,
    avatar_url: Option<String>,
    html_url: Option<String>,
    bio: Option<String>,
    description: Option<String>,
    blog: Option<String>,
    location: Option<String>,
    company: Option<String>,
    twitter_username: Option<String>,
}

#[derive(Debug, Deserialize)]
struct GhSocialAccount {
    provider: String,
    url: String,
}

#[derive(Debug, Deserialize)]
struct GhContributor {
    login: String,
    #[serde(rename = "type")]
    account_type: Option<String>,
    avatar_url: Option<String>,
    html_url: Option<String>,
    contributions: Option<u64>,
}
