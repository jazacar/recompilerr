import type { Game } from '../../../../data/model/Game';
import { useI18n } from '../../../../i18n/useI18n';
import { FormatHelper } from '../../../../util/FormatHelper';
import { AppButton } from '../../../components/AppButton';
import { AppIcon } from '../../../components/AppIcon';
import type { GameBuildAction } from '../GameBuildAction';
import { BuildStrategyAccordion } from './BuildStrategyAccordion';

export function OpenCodeIntelligenceCard({
  game,
  isAdmin,
  buildAction,
  onRecompile,
}: {
  game: Game;
  isAdmin: boolean;
  buildAction?: GameBuildAction;
  onRecompile: () => void;
}) {
  const { t, lang } = useI18n();
  const improvements = game.improvements ?? [];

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

      {game.repo ? (
        <div className="opencode-repo-grid">
          <div className="panel-card panel-card--compact" style={{ background: 'var(--bg-elevated)' }}>
            <div className="od-field">
              <span className="t-caption">{t('main_game_detail_repo_detected')}</span>
              <a
                href={game.repo.url}
                target="_blank"
                rel="noopener noreferrer"
                className="od-row t-mono"
                style={{ color: 'var(--brand-text)', marginTop: '2px' }}
              >
                <span className="od-truncate">{game.repo.name}</span>
                <AppIcon name="externalLink" size="13px" />
              </a>
              <span
                className="t-mono"
                style={{ color: 'var(--text-secondary)', fontSize: '0.75rem', marginTop: '4px' }}
              >
                <AppIcon name="gitCommit" size="13px" />
                {` ${game.repo.commit_hash} · ${game.repo.version}`}
              </span>
            </div>
          </div>

          <div className="panel-card panel-card--compact" style={{ background: 'var(--bg-elevated)' }}>
            <div className="od-field" style={{ '--od-gap': '6px' } as React.CSSProperties}>
              <div className="od-row" style={{ justifyContent: 'space-between', flexWrap: 'wrap' }}>
                <span className="t-caption">{t('main_game_detail_last_check')}</span>
                <span className="t-mono">
                  {FormatHelper.formatDateTime(game.repo.last_check_at, lang)}
                </span>
              </div>
              <div className="od-row" style={{ justifyContent: 'space-between', flexWrap: 'wrap' }}>
                <span className="t-caption">{t('main_game_detail_next_check')}</span>
                <span className="t-mono">
                  {FormatHelper.formatDateTime(game.repo.next_check_at, lang)}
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

      {isAdmin && game.strategy ? <BuildStrategyAccordion strategy={game.strategy} /> : null}
    </section>
  );
}
