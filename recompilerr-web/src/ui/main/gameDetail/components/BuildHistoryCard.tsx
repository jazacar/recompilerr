import type { GameBuildArtifact } from '../../../../data/model/GameBuildArtifact';
import { useI18n } from '../../../../i18n/useI18n';
import { FormatHelper } from '../../../../util/FormatHelper';
import { RecompilerrTestTags } from '../../../../util/RecompilerrTestTags';
import { AppButton } from '../../../components/AppButton';
import { AppIcon } from '../../../components/AppIcon';

export function BuildHistoryCard({
  builds,
  canExportCloud = false,
  isExportingArtifact,
  onDownloadArtifact,
  onExportArtifactToCloud,
}: {
  builds: GameBuildArtifact[];
  canExportCloud?: boolean;
  isExportingArtifact: (artifactId: string) => boolean;
  onDownloadArtifact: (artifactId: string) => void;
  onExportArtifactToCloud?: (artifactId: string) => void;
}) {
  const { t, lang } = useI18n();

  return (
    <aside
      className="panel-card od-stack"
      style={{ '--od-gap': '14px' } as React.CSSProperties}
      data-testid={RecompilerrTestTags.MAIN_GAME_DETAIL_BUILD_HISTORY}
    >
      <h2 className="t-h2">{t('main_game_detail_history_title')}</h2>
      {builds.length > 0 ? (
        builds.map((build) => {
          const size = build.size_bytes ? FormatHelper.formatBytes(build.size_bytes) : '—';
          return (
            <div key={build.id} className="build-history-item">
              <div className="od-field" style={{ '--od-gap': '4px' } as React.CSSProperties}>
                <div className="od-cluster" style={{ '--od-gap': '8px' } as React.CSSProperties}>
                  <span className="t-title t-mono">{build.version}</span>
                  <span
                    className="t-mono"
                    style={{ color: 'var(--text-muted)', fontSize: '0.75rem' }}
                  >
                    {build.commit_hash}
                  </span>
                  {build.is_current ? (
                    <span className="status-badge" data-tone="ready">
                      {t('main_game_detail_badge_latest')}
                    </span>
                  ) : null}
                </div>
                <span className="t-caption">
                  {FormatHelper.formatDateTime(build.created_at, lang)}
                  {' · '}
                  {t(
                    build.target_os === 'linux'
                      ? 'common_os_linux'
                      : build.target_os === 'steamdeck'
                        ? 'common_os_steamdeck'
                        : build.target_os === 'macos'
                          ? 'common_os_macos'
                          : 'common_os_windows',
                  )}
                  {' · '}
                  <span className="t-mono od-nowrap">{size}</span>
                  {build.encrypted ? ` · ${t('main_game_detail_build_encrypted')}` : null}
                </span>
                {build.repo_name ? (
                  build.repo_url ? (
                    <a
                      href={build.repo_url}
                      target="_blank"
                      rel="noopener noreferrer"
                      className="od-row t-mono build-history-item__repo"
                    >
                      <span className="od-truncate">{build.repo_name}</span>
                      <AppIcon name="externalLink" size="11px" />
                    </a>
                  ) : (
                    <span className="t-mono build-history-item__repo">{build.repo_name}</span>
                  )
                ) : null}
              </div>

              <div className="od-row" style={{ '--od-gap': '6px' } as React.CSSProperties}>
                <AppButton
                  variant="secondary"
                  size="sm"
                  icon="download"
                  iconSize="14px"
                  onClick={() => onDownloadArtifact(build.id)}
                >
                  <span>{t('common_download')}</span>
                </AppButton>
                {canExportCloud && onExportArtifactToCloud ? (
                  <AppButton
                    variant="secondary"
                    size="sm"
                    icon="cloud"
                    iconSize="14px"
                    loading={isExportingArtifact(build.id)}
                    aria-label={t('main_game_detail_export_cloud')}
                    title={t('main_game_detail_export_cloud')}
                    onClick={() => onExportArtifactToCloud(build.id)}
                  />
                ) : null}
              </div>
            </div>
          );
        })
      ) : (
        <p className="t-caption">{t('main_game_detail_no_builds')}</p>
      )}
    </aside>
  );
}
