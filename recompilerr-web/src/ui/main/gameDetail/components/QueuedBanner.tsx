import type { Game } from '../../../../data/model/Game';
import { useI18n } from '../../../../i18n/useI18n';
import { RecompilerrTestTags } from '../../../../util/RecompilerrTestTags';
import { AppIcon } from '../../../components/AppIcon';

// What the server writes in the label and in the log of a queued game
const WAITING_FOR_SPACE = 'Waiting for disk space';
const SPACE_NOTE = `[Scheduler] ${WAITING_FOR_SPACE}: `;
const PAUSED = /^Paused during quiet hours \(until (.+)\)$/;

/** Why a queued game does not start, if it is not just behind others. */
export function QueuedBanner({
  game,
  isAdmin,
  quietActive,
  quietResumeTime,
}: {
  game: Game;
  isAdmin: boolean;
  quietActive: boolean;
  quietResumeTime?: string | null;
}) {
  const { t } = useI18n();
  const label = game.progress_label ?? '';

  if (label === WAITING_FOR_SPACE) {
    // It names other games and files, so the server only sends it to administrators
    const note = isAdmin
      ? game.logs?.findLast((line) => line.msg.startsWith(SPACE_NOTE))?.msg.slice(SPACE_NOTE.length)
      : undefined;
    return (
      <div
        className="info-banner"
        role="status"
        data-testid={RecompilerrTestTags.MAIN_GAME_DETAIL_QUEUED_BANNER}
      >
        <div className="od-row od-fill" style={{ alignItems: 'flex-start' }}>
          <AppIcon name="hardDrive" size="18px" />
          <div className="od-field od-fill" style={{ '--od-gap': '4px' } as React.CSSProperties}>
            <span className="t-title">{t('main_game_detail_space_title')}</span>
            <span
              className="t-caption"
              style={{ color: 'var(--text-primary)', overflowWrap: 'anywhere' }}
            >
              {note || t('main_game_detail_space_desc')}
            </span>
          </div>
        </div>
      </div>
    );
  }

  // The label keeps the time also if the status of the server is older than the pause
  const resumeTime = PAUSED.exec(label)?.[1] ?? (quietActive ? quietResumeTime : null);
  if (!resumeTime) return null;
  return (
    <div
      className="info-banner"
      role="status"
      data-testid={RecompilerrTestTags.MAIN_GAME_DETAIL_QUEUED_BANNER}
    >
      <span className="od-row">
        <AppIcon name="moon" size="18px" />
        <span>{t('main_game_detail_quiet_banner', { time: resumeTime })}</span>
      </span>
    </div>
  );
}
