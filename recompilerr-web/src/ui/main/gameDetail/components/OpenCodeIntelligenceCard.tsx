import type { Game } from '../../../../data/model/Game';
import type { TargetOsId } from '../../../../data/model/TargetOsId';
import { useI18n } from '../../../../i18n/useI18n';
import { FormatHelper } from '../../../../util/FormatHelper';
import { AppButton } from '../../../components/AppButton';
import { AppIcon } from '../../../components/AppIcon';
import type { GameBuildAction } from '../GameBuildAction';
import { BuildStrategyAccordion } from './BuildStrategyAccordion';

export function OpenCodeIntelligenceCard({
  game,
  isAdmin,
  selectedOs,
  buildAction,
  onRecompile,
}: {
  game: Game;
  isAdmin: boolean;
  selectedOs?: TargetOsId;
  buildAction?: GameBuildAction;
  onRecompile: () => void;
}) {
  const { t, lang } = useI18n();
  const platformRepos = game.platform_repos ?? [];
  const activePlatform =
    platformRepos.find((p) => p.target_os === selectedOs) ??
    platformRepos.find((p) => Boolean(p.repo)) ??
    null;
  const effectiveRepo = activePlatform?.repo ?? game.repo ?? null;
  const effectiveStrategy = activePlatform?.strategy ?? game.strategy ?? null;
  const improvements =
    activePlatform && activePlatform.improvements.length > 0
      ? activePlatform.improvements
      : (game.improvements ?? []);

  return (
    <section className="panel-card opencode-card">
      <div className="od-row" style={{ justifyContent: 'space-between', flexWrap: 'wrap' }}>
        <h2 className="t-h2">{t('main_game_detail_opencode_title')}</h2>
        <span
          className="status-badge"
          style={{
            color: 'var(--brand-text)',
            background: 'var(--brand-soft)',
            borderColor: 'var(--brand-border)',
          }}
        >
          <AppIcon name="opencode" size="13px" />
          <span>{t('main_game_detail_opencode_badge')}</span>
        </span>
      </div>

      {game.status === 'update_available' ? (
        <div className="opencode-update-banner">
          <div className="od-field od-fill" style={{ '--od-gap': '4px' } as React.CSSProperties}>
            <span className="t-title" style={{ color: 'var(--status-update-text)' }}>
              {`${t('main_game_detail_update_banner_title')}${game.repo?.version ? ` (${game.repo.version})` : ''}`}
            </span>
            {game.update_summary ? (
              <span className="t-caption" style={{ color: 'var(--text-primary)' }}>
                {game.update_summary}
              </span>
            ) : null}
          </div>
          {isAdmin ? (
            <AppButton
              variant="primary"
              size="sm"
              icon="refresh"
              iconSize="14px"
              loading={buildAction === 'recompile'}
              disabled={buildAction !== undefined}
              onClick={onRecompile}
            >
              <span>{t('main_game_detail_recompile_with_version')}</span>
            </AppButton>
          ) : null}
        </div>
      ) : null}

      {platformRepos.length > 0 ? (
        <div className="opencode-platform-list">
          {platformRepos.map((item) => (
            <div key={item.target_os} className="opencode-platform-row">
              <div className="od-cluster" style={{ '--od-gap': '8px' } as React.CSSProperties}>
                <AppIcon name={item.target_os} size="14px" />
                <span className="t-title">{t(`common_os_${item.target_os}`)}</span>
                <span
                  className="status-badge"
                  data-tone={
                    item.status === 'update_available'
                      ? 'update'
                      : item.status === 'found'
                        ? 'ready'
                        : 'idle'
                  }
                >
                  {t(`main_game_detail_platform_status_${item.status}`)}
                </span>
              </div>
              {item.repo ? (
                <a
                  href={item.repo.url}
                  target="_blank"
                  rel="noopener noreferrer"
                  className="od-row t-mono opencode-platform-row__repo-link"
                  style={{ color: 'var(--brand-text)', fontSize: '0.8rem' }}
                >
                  <span className="od-truncate">{`${item.repo.name} · ${item.repo.commit_hash}`}</span>
                  <AppIcon name="externalLink" size="12px" />
                </a>
              ) : (
                <span className="t-caption">
                  {item.selection_reason || t('main_game_detail_upstream_unmatched_short')}
                </span>
              )}
            </div>
          ))}
        </div>
      ) : null}

      {effectiveRepo ? (
        <div className="opencode-repo-grid">
          <div className="panel-card panel-card--compact" style={{ background: 'var(--bg-elevated)' }}>
            <div className="od-field">
              <span className="t-caption">{t('main_game_detail_repo_detected')}</span>
              <a
                href={effectiveRepo.url}
                target="_blank"
                rel="noopener noreferrer"
                className="od-row t-mono"
                style={{ color: 'var(--brand-text)', marginTop: '2px' }}
              >
                <span className="od-truncate">{effectiveRepo.name}</span>
                <AppIcon name="externalLink" size="13px" />
              </a>
              <span
                className="t-mono"
                style={{ color: 'var(--text-secondary)', fontSize: '0.75rem', marginTop: '4px' }}
              >
                <AppIcon name="gitCommit" size="13px" />
                {` ${effectiveRepo.commit_hash} · ${effectiveRepo.version}`}
              </span>
            </div>
          </div>

          <div className="panel-card panel-card--compact" style={{ background: 'var(--bg-elevated)' }}>
            <div className="od-field" style={{ '--od-gap': '6px' } as React.CSSProperties}>
              <div className="od-row" style={{ justifyContent: 'space-between', flexWrap: 'wrap' }}>
                <span className="t-caption">{t('main_game_detail_last_check')}</span>
                <span className="t-mono">
                  {FormatHelper.formatDateTime(effectiveRepo.last_check_at, lang)}
                </span>
              </div>
              <div className="od-row" style={{ justifyContent: 'space-between', flexWrap: 'wrap' }}>
                <span className="t-caption">{t('main_game_detail_next_check')}</span>
                <span className="t-mono">
                  {FormatHelper.formatDateTime(effectiveRepo.next_check_at, lang)}
                </span>
              </div>
            </div>
          </div>
        </div>
      ) : null}

      <div className="od-stack" style={{ '--od-gap': '8px' } as React.CSSProperties}>
        <h3 className="t-title">{t('main_game_detail_improvements_title')}</h3>
        {improvements.length > 0 ? (
          <ul className="improvements-list">
            {improvements.map((line, idx) => (
              <li key={idx}>{line}</li>
            ))}
          </ul>
        ) : (
          <p className="t-caption">{t('main_game_detail_no_improvements')}</p>
        )}
      </div>

      {isAdmin && effectiveStrategy ? <BuildStrategyAccordion strategy={effectiveStrategy} /> : null}
    </section>
  );
}
