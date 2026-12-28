import type { BuildMetrics } from '../../../../data/model/BuildMetrics';
import type { Game } from '../../../../data/model/Game';
import { useI18n } from '../../../../i18n/useI18n';
import { isWaitingForUpload } from '../../../../util/isWaitingForUpload';
import { RecompilerrTestTags } from '../../../../util/RecompilerrTestTags';
import { AppButton } from '../../../components/AppButton';
import { AppIcon } from '../../../components/AppIcon';
import { ProgressBar } from '../../../components/ProgressBar';
import type { GameBuildAction } from '../GameBuildAction';
import { BuildActivityLine } from './BuildActivityLine';
import { BuildCpuUsageLine } from './BuildCpuUsageLine';
import { QueuedBanner } from './QueuedBanner';
import { TerminalLogsConsole } from './TerminalLogsConsole';

const PHASE_KEYS = [
  'main_game_detail_phase_0',
  'main_game_detail_phase_1',
  'main_game_detail_phase_2',
  'main_game_detail_phase_3',
  'main_game_detail_phase_4',
  'main_game_detail_phase_5',
] as const;

// How the diagnosis of the server starts when it is only about a build that waits for its upload
const BUILD_WAITS = 'The build is ready, but it could not be uploaded yet';

export function PipelineCard({
  game,
  isAdmin,
  buildMetrics = null,
  buildAction,
  isOpeningFullLog,
  quietActive = false,
  quietResumeTime,
  logsExpanded,
  logsErrorsOnly,
  onToggleLogsExpanded,
  onToggleLogsErrorsOnly,
  onCopyLogs,
  onDownloadFullLog,
  onRecompile,
  onCancelBuild,
}: {
  game: Game;
  isAdmin: boolean;
  buildMetrics?: BuildMetrics | null;
  buildAction?: GameBuildAction;
  isOpeningFullLog: boolean;
  quietActive?: boolean;
  quietResumeTime?: string | null;
  logsExpanded: boolean;
  logsErrorsOnly: boolean;
  onToggleLogsExpanded: () => void;
  onToggleLogsErrorsOnly: () => void;
  onCopyLogs: () => void;
  onDownloadFullLog: () => void;
  onRecompile: () => void;
  onCancelBuild: () => void;
}) {
  const { t } = useI18n();
  const isIndeterminate = game.build_activity?.indeterminate ?? false;
  // The build is ready: building it again would only repeat the work
  const isWaiting = isWaitingForUpload(game);
  // The card of the waiting uploads already says it, translated
  const diagnosis =
    game.pending_uploads?.length && game.error_diagnosis?.startsWith(BUILD_WAITS)
      ? null
      : game.error_diagnosis;
  const isFailed = game.status === 'failed' && !isWaiting;
  const canCancelBuild =
    isAdmin && ['queued', 'preparing', 'recompiling'].includes(game.status);

  return (
    <section className="panel-card od-stack" style={{ '--od-gap': '16px' } as React.CSSProperties}>
      <div className="od-row" style={{ justifyContent: 'space-between' }}>
        <h2 className="t-h2">{t('main_game_detail_pipeline_title')}</h2>
        {game.status === 'recompiling' && !isIndeterminate ? (
          <span className="t-mono" style={{ color: 'var(--status-working-text)' }}>
            {`${game.progress}%`}
          </span>
        ) : null}
      </div>

      <div className="pipeline-stepper" role="list">
        {PHASE_KEYS.map((key, idx) => {
          let stepState: 'pending' | 'done' | 'active' | 'error' = 'pending';
          if (isFailed && idx === game.phase_index) {
            stepState = 'error';
          } else if (
            game.status === 'ready' ||
            game.status === 'update_available' ||
            idx < game.phase_index
          ) {
            stepState = 'done';
          } else if (
            idx === game.phase_index &&
            (isWaiting ||
              ['recompiling', 'searching', 'preparing', 'queued'].includes(game.status))
          ) {
            stepState = 'active';
          }
          return (
            <div key={key} className="pipeline-step" data-state={stepState} role="listitem">
              <div className="pipeline-step__bar" />
              <span className="pipeline-step__label">{t(key)}</span>
            </div>
          );
        })}
      </div>

      {game.status === 'recompiling' ? (
        <ProgressBar
          value={game.progress}
          indeterminate={isIndeterminate}
          thick
          ariaLabel={game.title}
        />
      ) : null}

      {game.status === 'recompiling' && (game.build_activity || (isAdmin && buildMetrics)) ? (
        <div className="build-telemetry-row">
          {game.build_activity ? (
            <BuildActivityLine activity={game.build_activity} step={game.progress_label} />
          ) : null}
          {isAdmin && buildMetrics ? <BuildCpuUsageLine metrics={buildMetrics} /> : null}
        </div>
      ) : null}

      {game.status === 'recompiling' && game.stalled_since ? (
        <div
          className="info-banner"
          role="status"
          data-testid={RecompilerrTestTags.MAIN_GAME_DETAIL_STALL_NOTICE}
        >
          <span className="od-row">
            <AppIcon name="alertCircle" size="18px" />
            <span>
              {t('main_game_detail_stall_notice', {
                step: game.progress_label || t('main_game_detail_phase_3'),
              })}
            </span>
          </span>
        </div>
      ) : null}

      {canCancelBuild ? (
        <div className="od-cluster">
          <AppButton
            variant="danger"
            size="sm"
            icon="x"
            iconSize="14px"
            data-testid={RecompilerrTestTags.MAIN_GAME_DETAIL_BTN_CANCEL_BUILD}
            onClick={onCancelBuild}
          >
            <span>{t('main_game_detail_cancel_build')}</span>
          </AppButton>
        </div>
      ) : null}

      {game.status === 'queued' ? (
        <QueuedBanner
          game={game}
          isAdmin={isAdmin}
          quietActive={quietActive}
          quietResumeTime={quietResumeTime}
        />
      ) : null}

      {isWaiting && diagnosis ? (
        <div className="info-banner" role="status">
          <span className="t-caption" style={{ color: 'var(--text-primary)' }}>
            {diagnosis}
          </span>
        </div>
      ) : null}

      {isFailed ? (
        <div className="info-banner info-banner--error" role="alert">
          <div className="od-field od-fill" style={{ '--od-gap': '4px' } as React.CSSProperties}>
            <span className="t-title" style={{ color: 'var(--status-error-text)' }}>
              {t('main_game_detail_error_diagnosis_title')}
            </span>
            <span className="t-caption" style={{ color: 'var(--text-primary)' }}>
              {game.error_diagnosis || t('common_unknown_error')}
            </span>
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
              <span>{t('common_retry')}</span>
            </AppButton>
          ) : null}
        </div>
      ) : null}

      {isAdmin && ['ready', 'update_available'].includes(game.status) && diagnosis ? (
        <div
          className="info-banner"
          role="status"
          data-testid={RecompilerrTestTags.MAIN_GAME_DETAIL_PARTIAL_FAILURE}
        >
          <div className="od-field od-fill" style={{ '--od-gap': '4px' } as React.CSSProperties}>
            <span className="t-title">{t('main_game_detail_partial_failure_title')}</span>
            <span className="t-caption" style={{ color: 'var(--text-primary)' }}>
              {diagnosis}
            </span>
          </div>
        </div>
      ) : null}

      {isAdmin ? (
        <TerminalLogsConsole
          gameId={game.id}
          logs={game.logs ?? []}
          expanded={logsExpanded}
          errorsOnly={logsErrorsOnly}
          onToggleExpanded={onToggleLogsExpanded}
          onToggleErrorsOnly={onToggleLogsErrorsOnly}
          onCopyLogs={onCopyLogs}
          isOpeningFullLog={isOpeningFullLog}
          onDownloadFullLog={onDownloadFullLog}
        />
      ) : (
        <p
          className="t-caption"
          style={{
            padding: '12px',
            borderRadius: 'var(--radius-input)',
            background: 'var(--bg-elevated)',
          }}
          data-testid={RecompilerrTestTags.MAIN_GAME_DETAIL_LOGS_SIMPLIFIED}
        >
          {t('main_game_detail_logs_simplified')}
        </p>
      )}
    </section>
  );
}
