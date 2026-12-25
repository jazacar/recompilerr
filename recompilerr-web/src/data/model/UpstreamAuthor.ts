import type { UpstreamSocialLink } from './UpstreamSocialLink';

export interface UpstreamAuthor {
  login: string;
  name?: string | null;
  account_type: string;
  avatar_url?: string | null;
  html_url: string;
  bio?: string | null;
  blog?: string | null;
  location?: string | null;
  company?: string | null;
  twitter_username?: string | null;
  social_links: UpstreamSocialLink[];
}
