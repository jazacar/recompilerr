import { useEffect, useState } from 'react';
import type { Game } from '../../../../data/model/Game';
import type { PlatformRepoAssignment } from '../../../../data/model/PlatformRepoAssignment';
import type { TargetOsId } from '../../../../data/model/TargetOsId';
import { useI18n } from '../../../../i18n/useI18n';
import { RecompilerrTestTags } from '../../../../util/RecompilerrTestTags';
import { AppButton } from '../../../components/AppButton';
import { AppIcon } from '../../../components/AppIcon';
import { UpstreamAuthorHeader } from './UpstreamAuthorHeader';
import { UpstreamHomepageFrame } from './UpstreamHomepageFrame';
import { UpstreamReadmeViewport } from './UpstreamReadmeViewport';
import { UpstreamSocialLinksBar } from './UpstreamSocialLinksBar';

function normalizeRepoUrl(url?: string | null): string {
  return (url ?? '').trim().replace(/\/+$/, '').replace(/\.git$/i, '').toLowerCase();
}

export function UpstreamProjectShowcase({
  game,
  isAdmin,
  isRefreshing,
  selectedOs,
  onSelectOs,
  onRefreshProjects,
}: {
  game: Game;
  isAdmin: boolean;
  isRefreshing: boolean;
  selectedOs: TargetOsId;
  onSelectOs: (os: TargetOsId) => void;
  onRefreshProjects: () => void;
}) {
  const { t } = useI18n();
  const [viewMode, setViewMode] = useState<'readme' | 'homepage'>('readme');

  const rawAssignments: PlatformRepoAssignment[] =
    game.platform_repos && game.platform_repos.length > 0
      ? game.platform_repos
      : game.repo
        ? [
            {
              target_os: selectedOs,
              status: game.status === 'update_available' ? 'update_available' : 'found',
              repo: game.repo,
              strategy: game.strategy ?? null,
              selection_reason: null,
              compatibility_note: null,
              improvements: game.improvements ?? [],
              upstream: null,
            },
          ]
        : [];

  const matchedAssignments = rawAssignments.filter((item) => Boolean(item.repo));
  const uniqueRepoUrls = Array.from(
    new Set(matchedAssignments.map((item) => normalizeRepoUrl(item.repo?.url)).filter(Boolean)),
  );
  const hasUnmatched = rawAssignments.some((item) => !item.repo);
  const isUnified =
    rawAssignments.length > 0 && uniqueRepoUrls.length === 1 && !hasUnmatched;

  const activeAssignment =
    (isUnified
      ? matchedAssignments[0]
      : rawAssignments.find((item) => item.target_os === selectedOs)) ??
    matchedAssignments[0] ??
    rawAssignments[0] ??
    null;

  const activeRepo = activeAssignment?.repo ?? null;
  const activeUpstream = activeAssignment?.upstream ?? null;
  const canPreviewHomepage = Boolean(
    activeUpstream?.homepage && activeUpstream.homepage_embeddable,
  );

  useEffect(() => {
    if (!canPreviewHomepage && viewMode === 'homepage') {
      setViewMode('readme');
    }
  }, [canPreviewHomepage, viewMode]);

  if (rawAssignments.length === 0) {
    return null;
  }

  return (
    <section
      id="upstream-project-showcase"
      className="panel-card upstream-showcase"
      data-testid={RecompilerrTestTags.MAIN_GAME_DETAIL_UPSTREAM_SHOWCASE}
    >
      <div className="upstream-showcase__topbar">
        <div className="od-cluster" style={{ '--od-gap': '10px' } as React.CSSProperties}>
          <span className="status-badge" style={{ color: 'var(--brand-text)', background: 'var(--brand-soft)', borderColor: 'var(--brand-border)' }}>
            <AppIcon name="bookOpen" size="13px" />
            <span>{t('main_game_detail_upstream_eyebrow')}</span>
          </span>
          {isUnified ? (
            <div className="od-cluster" style={{ '--od-gap': '6px' } as React.CSSProperties}>
              <span className="t-caption">{t('main_game_detail_upstream_powers_label')}</span>
              {rawAssignments.map((item) => (
                <span key={item.target_os} className="upstream-os-badge">
                  <AppIcon name={item.target_os} size="12px" />
                  <span>{t(`common_os_${item.target_os}`)}</span>
                </span>
              ))}
            </div>
          ) : (
            <span className="t-caption">{t('main_game_detail_upstream_multi_repo_hint')}</span>
          )}
        </div>

        <div className="od-cluster" style={{ '--od-gap': '8px' } as React.CSSProperties}>
          {canPreviewHomepage ? (
            <div className="segmented" role="group" aria-label={t('main_game_detail_upstream_view_mode_aria')}>
              <button
                type="button"
                className="segmented__btn"
                aria-pressed={viewMode === 'readme'}
                onClick={() => setViewMode('readme')}
              >
                <AppIcon name="bookOpen" size="13px" />
                <span>{t('main_game_detail_upstream_tab_readme')}</span>
              </button>
              <button
                type="button"
                className="segmented__btn"
                aria-pressed={viewMode === 'homepage'}
                data-testid={RecompilerrTestTags.MAIN_GAME_DETAIL_UPSTREAM_HOMEPAGE_TOGGLE}
                onClick={() => setViewMode('homepage')}
              >
                <AppIcon name="globe" size="13px" />
                <span>{t('main_game_detail_upstream_tab_homepage')}</span>
              </button>
            </div>
          ) : null}

          {isAdmin ? (
            <AppButton
              variant="secondary"
              size="sm"
              icon="refresh"
              iconSize="13px"
              loading={isRefreshing}
              data-testid={RecompilerrTestTags.MAIN_GAME_DETAIL_UPSTREAM_REFRESH_BTN}
              onClick={onRefreshProjects}
            >
              <span>{t('main_game_detail_upstream_refresh_btn')}</span>
            </AppButton>
          ) : null}
        </div>
      </div>

      {!isUnified && rawAssignments.length > 1 ? (
        <div
          className="upstream-platform-tabs"
          role="tablist"
          aria-label={t('main_game_detail_upstream_platforms_aria')}
        >
          {rawAssignments.map((item) => {
            const isActive = activeAssignment?.target_os === item.target_os;
            return (
              <button
                key={item.target_os}
                type="button"
                role="tab"
                aria-selected={isActive}
                className={`upstream-platform-tab ${isActive ? 'upstream-platform-tab--active' : ''}`}
                data-testid={`${RecompilerrTestTags.MAIN_GAME_DETAIL_UPSTREAM_TAB_PREFIX}${item.target_os}`}
                onClick={() => onSelectOs(item.target_os)}
              >
                <AppIcon name={item.target_os} size="14px" />
                <span className="upstream-platform-tab__label">
                  {t(`common_os_${item.target_os}`)}
                </span>
                <span className="upstream-platform-tab__repo t-mono">
                  {item.repo ? item.repo.name : t('main_game_detail_upstream_unmatched_short')}
                </span>
              </button>
            );
          })}
        </div>
      ) : null}

      {activeRepo ? (
        <>
          <UpstreamAuthorHeader repo={activeRepo} upstream={activeUpstream} />

          {activeAssignment?.selection_reason || activeAssignment?.compatibility_note ? (
            <div className="upstream-rationale-box">
              {activeAssignment.selection_reason ? (
                <p className="t-caption" style={{ color: 'var(--text-primary)' }}>
                  <strong>{`${t('main_game_detail_upstream_selection_reason')}: `}</strong>
                  {activeAssignment.selection_reason}
                </p>
              ) : null}
              {activeAssignment.compatibility_note ? (
                <p className="t-caption" style={{ color: 'var(--status-warning-text, var(--status-update-text))' }}>
                  <strong>{`${t('main_game_detail_upstream_compat_note')}: `}</strong>
                  {activeAssignment.compatibility_note}
                </p>
              ) : null}
            </div>
          ) : null}

          <UpstreamSocialLinksBar repo={activeRepo} upstream={activeUpstream} />

          {viewMode === 'homepage' && canPreviewHomepage && activeUpstream?.homepage ? (
            <UpstreamHomepageFrame
              homepageUrl={activeUpstream.homepage}
              projectName={activeUpstream.full_name || activeRepo.name}
            />
          ) : (
            <UpstreamReadmeViewport
              readmeHtml={activeUpstream?.readme_html}
              repoUrl={activeUpstream?.html_url || activeRepo.url}
            />
          )}
        </>
      ) : (
        <div className="upstream-readme-empty">
          <p className="t-title">
            {t('main_game_detail_upstream_no_project_platform', {
              os: t(`common_os_${activeAssignment?.target_os ?? selectedOs}`),
            })}
          </p>
          {activeAssignment?.selection_reason ? (
            <p className="t-caption">{activeAssignment.selection_reason}</p>
          ) : null}
        </div>
      )}
    </section>
  );
}
