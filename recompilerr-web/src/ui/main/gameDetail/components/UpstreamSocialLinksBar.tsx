import type { GameRepo } from '../../../../data/model/GameRepo';
import type { UpstreamProjectMetadata } from '../../../../data/model/UpstreamProjectMetadata';
import { useI18n } from '../../../../i18n/useI18n';
import { RecompilerrTestTags } from '../../../../util/RecompilerrTestTags';
import { AppIcon } from '../../../components/AppIcon';

export function UpstreamSocialLinksBar({
  repo,
  upstream,
}: {
  repo: GameRepo;
  upstream?: UpstreamProjectMetadata | null;
}) {
  const { t } = useI18n();
  const repoUrl = upstream?.html_url || repo.url;
  const cleanRepoUrl = repoUrl.replace(/\/+$/, '');
  const fundingLinks = upstream?.funding_links ?? [];
  const socialLinks = [
    ...(upstream?.author?.social_links ?? []),
    ...(upstream?.community_links ?? []),
  ].filter((link, idx, arr) => arr.findIndex((other) => other.url === link.url) === idx);

  return (
    <div
      className="upstream-social-bar"
      data-testid={RecompilerrTestTags.MAIN_GAME_DETAIL_UPSTREAM_SOCIAL_BAR}
    >
      <div className="od-cluster" style={{ '--od-gap': '8px' } as React.CSSProperties}>
        <a
          href={cleanRepoUrl}
          target="_blank"
          rel="noopener noreferrer"
          className="app-btn app-btn--primary app-btn--sm"
        >
          <AppIcon name="star" size="14px" />
          <span>{t('main_game_detail_upstream_view_github')}</span>
          <AppIcon name="externalLink" size="12px" />
        </a>

        {fundingLinks.slice(0, 3).map((fund) => (
          <a
            key={fund.url}
            href={fund.url}
            target="_blank"
            rel="noopener noreferrer"
            className="app-btn app-btn--secondary app-btn--sm upstream-sponsor-btn"
          >
            <AppIcon name="heart" size="14px" />
            <span>{fund.label || t('main_game_detail_upstream_sponsor_author')}</span>
          </a>
        ))}

        <a
          href={`${cleanRepoUrl}/releases`}
          target="_blank"
          rel="noopener noreferrer"
          className="upstream-link-pill"
        >
          <span>{t('main_game_detail_upstream_releases')}</span>
          <AppIcon name="externalLink" size="11px" />
        </a>
        <a
          href={`${cleanRepoUrl}/issues`}
          target="_blank"
          rel="noopener noreferrer"
          className="upstream-link-pill"
        >
          <span>{t('main_game_detail_upstream_issues')}</span>
          <AppIcon name="externalLink" size="11px" />
        </a>
      </div>

      {socialLinks.length > 0 ? (
        <div className="od-cluster" style={{ '--od-gap': '6px' } as React.CSSProperties}>
          {socialLinks.map((social) => (
            <a
              key={social.url}
              href={social.url}
              target="_blank"
              rel="noopener noreferrer"
              className="upstream-link-pill"
            >
              <AppIcon name="globe" size="12px" />
              <span>{social.label}</span>
              <AppIcon name="externalLink" size="11px" />
            </a>
          ))}
        </div>
      ) : null}
    </div>
  );
}
