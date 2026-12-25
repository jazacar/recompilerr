use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use super::upstream_author::UpstreamAuthor;
use super::upstream_contributor::UpstreamContributor;
use super::upstream_funding_link::UpstreamFundingLink;
use super::upstream_social_link::UpstreamSocialLink;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct UpstreamProjectMetadata {
    pub full_name: String,
    pub html_url: String,
    pub description: Option<String>,
    pub homepage: Option<String>,
    #[serde(default)]
    pub homepage_embeddable: bool,
    pub language: Option<String>,
    #[serde(default)]
    pub topics: Vec<String>,
    pub license_spdx: Option<String>,
    #[serde(default)]
    pub stars: u64,
    #[serde(default)]
    pub forks: u64,
    #[serde(default)]
    pub default_branch: String,
    pub latest_release_tag: Option<String>,
    pub opengraph_image_url: Option<String>,
    pub author: Option<UpstreamAuthor>,
    #[serde(default)]
    pub contributors: Vec<UpstreamContributor>,
    #[serde(default)]
    pub funding_links: Vec<UpstreamFundingLink>,
    #[serde(default)]
    pub community_links: Vec<UpstreamSocialLink>,
    pub readme_html: Option<String>,
    pub fetched_at: String,
}
