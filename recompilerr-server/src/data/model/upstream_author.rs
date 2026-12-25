use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use super::upstream_social_link::UpstreamSocialLink;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct UpstreamAuthor {
    pub login: String,
    pub name: Option<String>,
    pub account_type: String,
    pub avatar_url: Option<String>,
    pub html_url: String,
    pub bio: Option<String>,
    pub blog: Option<String>,
    pub location: Option<String>,
    pub company: Option<String>,
    pub twitter_username: Option<String>,
    #[serde(default)]
    pub social_links: Vec<UpstreamSocialLink>,
}
