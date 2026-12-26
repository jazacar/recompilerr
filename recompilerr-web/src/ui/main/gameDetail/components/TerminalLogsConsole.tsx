import { useMemo } from 'react';
import type { GameLogEntry } from '../../../../data/model/GameLogEntry';
import { useI18n } from '../../../../i18n/useI18n';
import { RecompilerrTestTags } from '../../../../util/RecompilerrTestTags';
import { AppButton } from '../../../components/AppButton';
import { AppIcon } from '../../../components/AppIcon';
import { useTerminalAutoScroll } from '../useTerminalAutoScroll';

export function TerminalLogsConsole({
  gameId,
  logs,
  expanded,
  errorsOnly,
  isOpeningFullLog,
  onToggleExpanded,
  onToggleErrorsOnly,
  onCopyLogs,
  onDownloadFullLog,
}: {
  gameId?: string;
  logs: GameLogEntry[];
  expanded: boolean;
  errorsOnly: boolean;
  isOpeningFullLog: boolean;
  onToggleExpanded: () => void;
  onToggleErrorsOnly: () => void;
  onCopyLogs: () => void;
  onDownloadFullLog: () => void;
}) {
  const { t } = useI18n();
  const filtered = useMemo(
    () =>
      errorsOnly
        ? logs.filter((entry) => entry.level === 'error' || entry.level === 'warn')
        : logs,
    [errorsOnly, logs],
  );

  const { containerRef, isFollowing, handleScroll, handleGoToLatest } = useTerminalAutoScroll({
    gameId,
    expanded,
    errorsOnly,
    filtered,
  });

  return (
    <div
      className="terminal-console"
      data-testid={RecompilerrTestTags.MAIN_GAME_DETAIL_LOGS_CONSOLE}
    >
      <div className="terminal-console__bar">
        <AppButton
          variant="ghost"
          size="sm"
          style={{ color: '#E2E8F0' }}
          aria-expanded={expanded}
          data-testid={RecompilerrTestTags.MAIN_GAME_DETAIL_LOGS_TOGGLE_BTN}
          onClick={onToggleExpanded}
        >
          <AppIcon name="terminal" size="14px" />
          <span>{t('main_game_detail_logs_toggle')}</span>
          <AppIcon name={expanded ? 'chevronDown' : 'chevronRight'} size="14px" />
        </AppButton>

        <div className="od-cluster">
          <AppButton
            variant="ghost"
            size="sm"
            style={{ color: errorsOnly ? '#FCA5A5' : '#94A3B8' }}
            aria-pressed={errorsOnly}
            data-testid={RecompilerrTestTags.MAIN_GAME_DETAIL_LOGS_ERRORS_BTN}
            onClick={onToggleErrorsOnly}
          >
            <span>{t('main_game_detail_logs_errors_only')}</span>
          </AppButton>
          <AppButton
            variant="ghost"
            size="sm"
            icon="copy"
            iconSize="14px"
            style={{ color: '#E2E8F0' }}
            onClick={onCopyLogs}
          >
            <span>{t('main_game_detail_copy_logs')}</span>
          </AppButton>
          <AppButton
            variant="ghost"
            size="sm"
            icon="download"
            iconSize="14px"
            style={{ color: '#E2E8F0' }}
            loading={isOpeningFullLog}
            data-testid={RecompilerrTestTags.MAIN_GAME_DETAIL_BTN_FULL_LOG}
            onClick={onDownloadFullLog}
          >
            <span>{t('main_game_detail_full_log')}</span>
          </AppButton>
        </div>
      </div>

      {expanded ? (
        <div className="terminal-console__body">
          <div
            ref={containerRef}
            className="terminal-console__lines"
            role="log"
            data-testid={RecompilerrTestTags.MAIN_GAME_DETAIL_LOGS_BODY}
            onScroll={handleScroll}
          >
            {filtered.length > 0 ? (
              filtered.map((entry, idx) => (
                <div key={`${entry.ts}-${idx}`} className={`log-line log-line--${entry.level}`}>
                  <span className="log-line__ts">{entry.ts}</span>
                  <span className="log-line__msg">{entry.msg}</span>
                </div>
              ))
            ) : (
              <div className="log-line">
                <span className="log-line__ts">—</span>
                <span className="log-line__msg">
                  {errorsOnly
                    ? t('main_game_detail_logs_errors_empty')
                    : t('main_game_detail_logs_empty')}
                </span>
              </div>
            )}
          </div>

          {!isFollowing ? (
            <AppButton
              variant="primary"
              size="sm"
              icon="chevronDown"
              iconSize="14px"
              className="terminal-console__latest-btn"
              data-testid={RecompilerrTestTags.MAIN_GAME_DETAIL_LOGS_LATEST_BTN}
              onClick={handleGoToLatest}
            >
              <span>{t('main_game_detail_logs_go_to_latest')}</span>
            </AppButton>
          ) : null}
        </div>
      ) : null}
    </div>
  );
}
