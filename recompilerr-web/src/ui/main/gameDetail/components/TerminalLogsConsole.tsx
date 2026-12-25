import type { GameLogEntry } from '../../../../data/model/GameLogEntry';
import { useI18n } from '../../../../i18n/useI18n';
import { RecompilerrTestTags } from '../../../../util/RecompilerrTestTags';
import { AppButton } from '../../../components/AppButton';
import { AppIcon } from '../../../components/AppIcon';

export function TerminalLogsConsole({
  logs,
  expanded,
  errorsOnly,
  isOpeningFullLog,
  onToggleExpanded,
  onToggleErrorsOnly,
  onCopyLogs,
  onDownloadFullLog,
}: {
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
  const filtered = errorsOnly
    ? logs.filter((entry) => entry.level === 'error' || entry.level === 'warn')
    : logs;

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
        <div className="terminal-console__lines" role="log">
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
      ) : null}
    </div>
  );
}
