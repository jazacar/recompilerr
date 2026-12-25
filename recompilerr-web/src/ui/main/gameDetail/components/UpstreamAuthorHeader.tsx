import type { GameRepo } from '../../../../data/model/GameRepo';
import type { UpstreamProjectMetadata } from '../../../../data/model/UpstreamProjectMetadata';
import { useI18n } from '../../../../i18n/useI18n';
import { RecompilerrTestTags } from '../../../../util/RecompilerrTestTags';
import { AppIcon } from '../../../components/AppIcon';

export function UpstreamAuthorHeader({
  repo,
  upstream,
}: {
  repo: GameRepo;
  upstream?: UpstreamProjectMetadata | null;
}) {
  const { t } = useI18n();
  const author = upstream?.author ?? null;
  const fallbackOwner = repo.name.includes('/') ? repo.name.split('/')[0] : repo.name;
  const authorLogin = author?.login ?? fallbackOwner;
  const authorName = author?.name || authorLogin;
  const authorUrl = author?.html_url ?? `https://github.com/${encodeURIComponent(authorLogin)}`;
  const initials = authorLogin.slice(0, 2).toUpperCase();
  const contributors = upstream?.contributors ?? [];

  return (
    <div
      className="upstream-author-header"
      data-testid={RecompilerrTestTags.MAIN_GAME_DETAIL_UPSTREAM_AUTHOR}
    >
      <div className="upstream-author-header__identity">
        <a
          href={authorUrl}
          target="_blank"
          rel="noopener noreferrer"
          className="upstream-author-header__avatar"
          aria-label={authorName}
        >
          {author?.avatar_url ? (
            <img src={author.avatar_url} alt={authorName} loading="lazy" />
          ) : (
            <span>{initials}</span>
          )}
        </a>

        <div className="upstream-author-header__meta">
          <div className="od-cluster" style={{ '--od-gap': '8px' } as React.CSSProperties}>
            <a
              href={repo.url}
              target="_blank"
              rel="noopener noreferrer"
              className="upstream-author-header__repo-link t-h2"
            >
              <span>{upstream?.full_name || repo.name}</span>
              <AppIcon name="externalLink" size="15px" />
            </a>
            {upstream?.license_spdx ? (
              <span className="upstream-pill">
                <AppIcon name="shield" size="12px" />
                <span>{upstream.license_spdx}</span>
              </span>
            ) : null}
            {upstream?.language ? (
              <span className="upstream-pill">
                <AppIcon name="code" size="12px" />
                <span>{upstream.language}</span>
              </span>
            ) : null}
          </div>

          <div className="od-cluster" style={{ '--od-gap': '8px' } as React.CSSProperties}>
            <span className="t-caption">{t('main_game_detail_upstream_by')}</span>
            <a
              href={authorUrl}
              target="_blank"
              rel="noopener noreferrer"
              className="upstream-author-header__author-link"
            >
              <strong>{authorName}</strong>
              <span className="t-mono">{`@${authorLogin}`}</span>
            </a>
            {author?.account_type === 'Organization' ? (
              <span className="upstream-pill upstream-pill--subtle">
                {t('main_game_detail_upstream_org_badge')}
              </span>
            ) : null}
          </div>

          {upstream?.description || author?.bio ? (
            <p className="upstream-author-header__desc">
              {upstream?.description || author?.bio}
            </p>
          ) : null}

          {upstream?.topics && upstream.topics.length > 0 ? (
            <div className="od-cluster" style={{ '--od-gap': '6px', marginTop: '4px' } as React.CSSProperties}>
              {upstream.topics.slice(0, 8).map((topic) => (
                <span key={topic} className="upstream-topic-chip">
                  {topic}
                </span>
              ))}
            </div>
          ) : null}
        </div>
      </div>

      <div className="upstream-author-header__stats">
        {upstream ? (
          <div className="upstream-stat-strip">
            <div className="upstream-stat">
              <AppIcon name="star" size="14px" />
              <span className="t-mono">{upstream.stars.toLocaleString()}</span>
              <span className="t-caption">{t('main_game_detail_upstream_stars')}</span>
            </div>
            <div className="upstream-stat">
              <AppIcon name="gitFork" size="14px" />
              <span className="t-mono">{upstream.forks.toLocaleString()}</span>
              <span className="t-caption">{t('main_game_detail_upstream_forks')}</span>
            </div>
          </div>
        ) : null}

        <div className="upstream-commit-chip t-mono">
          <AppIcon name="gitCommit" size="13px" />
          <span>{`${repo.version} · ${repo.commit_hash}`}</span>
        </div>

        {contributors.length > 0 ? (
          <div className="upstream-contributors">
            <span className="t-caption">{t('main_game_detail_upstream_contributors')}</span>
            <div className="upstream-contributors__avatars">
              {contributors.slice(0, 8).map((contributor) => (
                <a
                  key={contributor.login}
                  href={contributor.profile_url}
                  target="_blank"
                  rel="noopener noreferrer"
                  className="upstream-contributor-avatar"
                  title={`${contributor.login} (${contributor.contributions})`}
                >
                  {contributor.avatar_url ? (
                    <img
                      src={contributor.avatar_url}
                      alt={contributor.login}
                      loading="lazy"
                    />
                  ) : (
                    <span>{contributor.login.slice(0, 2).toUpperCase()}</span>
                  )}
                </a>
              ))}
            </div>
          </div>
        ) : null}
      </div>
    </div>
  );
}
