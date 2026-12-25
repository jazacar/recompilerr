import type { UpstreamAuthor } from './UpstreamAuthor';
import type { UpstreamContributor } from './UpstreamContributor';
import type { UpstreamFundingLink } from './UpstreamFundingLink';
import type { UpstreamSocialLink } from './UpstreamSocialLink';

export interface UpstreamProjectMetadata {
  full_name: string;
  html_url: string;
  description?: string | null;
  homepage?: string | null;
  homepage_embeddable: boolean;
  language?: string | null;
  topics: string[];
  license_spdx?: string | null;
  stars: number;
  forks: number;
  default_branch: string;
  latest_release_tag?: string | null;
  opengraph_image_url?: string | null;
  author?: UpstreamAuthor | null;
  contributors: UpstreamContributor[];
  funding_links: UpstreamFundingLink[];
  community_links: UpstreamSocialLink[];
  readme_html?: string | null;
  fetched_at: string;
}
