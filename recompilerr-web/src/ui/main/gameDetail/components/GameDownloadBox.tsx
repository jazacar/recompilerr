import { useState } from 'react';
import type { Game } from '../../../../data/model/Game';
import type { TargetOsConfig } from '../../../../data/model/TargetOsConfig';
import type { TargetOsId } from '../../../../data/model/TargetOsId';
import { useI18n } from '../../../../i18n/useI18n';
import { ClientOsHelper } from '../../../../util/ClientOsHelper';
import { FormatHelper } from '../../../../util/FormatHelper';
import { isWaitingForUpload } from '../../../../util/isWaitingForUpload';
import { RecompilerrTestTags } from '../../../../util/RecompilerrTestTags';
import { AppButton } from '../../../components/AppButton';
import { AppIcon } from '../../../components/AppIcon';
import type { GameBuildAction } from '../GameBuildAction';

const BUILDABLE_OS = ['windows', 'linux', 'steamdeck'] as const;

const COMPILE_LABEL_KEYS = {
  windows: 'main_game_detail_compile_win',
  linux: 'main_game_detail_compile_linux',
  steamdeck: 'main_game_detail_compile_steamdeck',
} as const;

export function GameDownloadBox({
  game,
  isAdmin,
  canTriggerJobs,
  canExportCloud,
  isExportingCloud,
  buildAction,
  enabledOs,
  selectedOs: controlledOs,
  onSelectOs,
  onScrollToShowcase,
  onDownload,
  onExportCloud,
  onRecompile,
  onCompileTarget,
  onCompileMissing,
}: {
  game: Game;
  isAdmin: boolean;
  canTriggerJobs?: boolean;
  canExportCloud: boolean;
  isExportingCloud: boolean;
  buildAction?: GameBuildAction;
  enabledOs?: TargetOsConfig;
  selectedOs?: TargetOsId;
  onSelectOs?: (os: TargetOsId) => void;
  onScrollToShowcase?: () => void;
  onDownload: (targetOs: TargetOsId) => void;
  onExportCloud: (targetOs: TargetOsId) => void;
  onRecompile: () => void;
  onCompileTarget: (targetOs: TargetOsId) => void;
  onCompileMissing: () => void;
}) {
  const { t, lang } = useI18n();
  const isWaiting = isWaitingForUpload(game);
  const allowJobActions = isAdmin || Boolean(canTriggerJobs);
  const missingOs = allowJobActions
    ? BUILDABLE_OS.filter(
        (os) =>
          enabledOs?.[os] &&
          !game.os_ready?.[os] &&
          // It is built: it only waits for its upload
          !game.pending_uploads?.some(({ target_os }) => target_os === os),
      )
    : [];
  const isOsSelectable = (os: (typeof BUILDABLE_OS)[number]) =>
    missingOs.includes(os) || Boolean(game.os_ready?.[os]);

  const [uncontrolledSelection, setUncontrolledSelection] = useState<{
    gameId: string;
    hadBuild: boolean;
    os: (typeof BUILDABLE_OS)[number];
  } | null>(null);

  const isControlled = controlledOs !== undefined;
  const preferredOs = (() => {
    if (!game.has_build && missingOs.length > 0) {
      const clientOrder = ClientOsHelper.getOsPreferenceOrder(ClientOsHelper.detectClientOs());
      const preferredMissing = clientOrder.find((os) =>
        missingOs.includes(os as (typeof BUILDABLE_OS)[number]),
      );
      if (preferredMissing) {
        return preferredMissing as (typeof BUILDABLE_OS)[number];
      }
      return missingOs[0];
    }
    return ClientOsHelper.resolvePreferredOs(game, undefined, BUILDABLE_OS);
  })();
  const controlledBuildable =
    controlledOs && BUILDABLE_OS.includes(controlledOs as (typeof BUILDABLE_OS)[number])
      ? (controlledOs as (typeof BUILDABLE_OS)[number])
      : undefined;
  const enforceSelectable = game.has_build || missingOs.length > 0;

  const selectedOs: (typeof BUILDABLE_OS)[number] = isControlled
    ? controlledBuildable && (!enforceSelectable || isOsSelectable(controlledBuildable))
      ? controlledBuildable
      : preferredOs
    : uncontrolledSelection &&
        uncontrolledSelection.gameId === game.id &&
        (uncontrolledSelection.hadBuild || !game.has_build) &&
        (!enforceSelectable || isOsSelectable(uncontrolledSelection.os))
      ? uncontrolledSelection.os
      : preferredOs;

  const setSelectedOs = (os: (typeof BUILDABLE_OS)[number]) => {
    if (!isControlled) {
      setUncontrolledSelection({ gameId: game.id, hadBuild: game.has_build, os });
    }
    onSelectOs?.(os);
  };

  const isMissing = missingOs.includes(selectedOs);
  const isWorking = ['recompiling', 'searching', 'preparing', 'queued'].includes(game.status);

  const activeAssignment = game.platform_repos?.find((p) => p.target_os === selectedOs);
  const creditRepo = activeAssignment?.repo ?? game.repo ?? null;
  const creditAuthor =
    activeAssignment?.upstream?.author?.login ??
    (creditRepo?.name.includes('/') ? creditRepo.name.split('/')[0] : null);

  const matchingBuild = ClientOsHelper.findBuildForOs(game, selectedOs) ?? game.builds?.[0];

  const sizeBytes = matchingBuild?.size_bytes || game.latest_build_size_bytes || 0;
  const sizeLabel = sizeBytes > 0 ? FormatHelper.formatBytes(sizeBytes) : '—';
  const buildDate = FormatHelper.formatDateTime(
    matchingBuild?.created_at ?? game.latest_build_at ?? game.updated_at,
    lang,
  );

  if (!game.has_build) {
    return (
      <div className="download-hero-box">
        <div
          className="od-row"
          style={{ justifyContent: 'space-between', flexWrap: 'wrap', gap: '12px' }}
        >
          <div className="od-field">
            <span className="t-title">
              {t(isWaiting ? 'main_game_detail_no_builds_waiting' : 'main_game_detail_no_builds')}
            </span>
            {isWaiting ? null : (
              <span className="t-caption">{t(`common_status_${game.status}`)}</span>
            )}
          </div>
          {allowJobActions && missingOs.length === 0 && !isWaiting ? (
            <AppButton
              variant="primary"
              icon="sparkles"
              loading={buildAction === 'recompile'}
              disabled={isWorking || buildAction !== undefined}
              onClick={onRecompile}
            >
              <span>{t('main_game_detail_recompile_now')}</span>
            </AppButton>
          ) : null}
        </div>
        {allowJobActions && missingOs.length > 0 ? (
          <div className="download-hero-box__row">
            <AppButton
              variant="primary"
              size="lg"
              icon="sparkles"
              iconSize="18px"
              loading={buildAction === 'target'}
              disabled={isWorking || buildAction !== undefined}
              data-testid={RecompilerrTestTags.MAIN_GAME_DETAIL_BTN_COMPILE_TARGET}
              onClick={() => onCompileTarget(selectedOs)}
            >
              <span>{t(COMPILE_LABEL_KEYS[selectedOs])}</span>
            </AppButton>

            {missingOs.length > 1 ? (
              <AppButton
                variant="secondary"
                size="lg"
                icon="refresh"
                iconSize="18px"
                loading={buildAction === 'recompile'}
                disabled={isWorking || buildAction !== undefined}
                onClick={onRecompile}
              >
                <span>{t('main_game_detail_recompile_now')}</span>
              </AppButton>
            ) : null}

            <div
              className="segmented"
              role="group"
              aria-label={t('main_game_detail_target_os_aria')}
            >
              {BUILDABLE_OS.map((os) => {
                const enabled = missingOs.includes(os);
                return (
                  <button
                    key={os}
                    type="button"
                    className={`segmented__btn ${enabled ? 'segmented__btn--pending' : ''}`}
                    aria-pressed={selectedOs === os}
                    disabled={!enabled}
                    title={enabled ? t('main_game_detail_os_pending') : undefined}
                    data-testid={`${RecompilerrTestTags.MAIN_GAME_DETAIL_OS_PREFIX}${os}`}
                    onClick={() => setSelectedOs(os)}
                  >
                    <AppIcon name={os} size="13px" />
                    <span>{t(`common_os_${os}`)}</span>
                  </button>
                );
              })}
              <button
                type="button"
                className="segmented__btn"
                aria-pressed="false"
                disabled
                title={t('common_coming_soon')}
              >
                <AppIcon name="macos" size="13px" />
                <span>{t('common_os_macos')}</span>
              </button>
            </div>
          </div>
        ) : null}
        {creditRepo ? (
          <button
            type="button"
            className="hero-upstream-credit"
            data-testid={RecompilerrTestTags.MAIN_GAME_DETAIL_HERO_CREDIT}
            onClick={onScrollToShowcase}
          >
            <AppIcon name="bookOpen" size="13px" />
            <span>
              {creditAuthor
                ? t('main_game_detail_hero_credit_with_author', {
                    repo: creditRepo.name,
                    author: `@${creditAuthor}`,
                  })
                : t('main_game_detail_hero_credit_repo', { repo: creditRepo.name })}
            </span>
          </button>
        ) : null}
      </div>
    );
  }

  const downloadLabelKey =
    selectedOs === 'linux'
      ? 'main_game_detail_download_linux'
      : selectedOs === 'steamdeck'
        ? 'main_game_detail_download_steamdeck'
        : 'main_game_detail_download_win';

  const summaryKey =
    selectedOs === 'linux'
      ? 'main_game_detail_portable_summary_linux'
      : selectedOs === 'steamdeck'
        ? 'main_game_detail_portable_summary_steamdeck'
        : 'main_game_detail_portable_summary';

  const hintKey =
    selectedOs === 'linux'
      ? 'main_game_detail_portable_hint_linux'
      : selectedOs === 'steamdeck'
        ? 'main_game_detail_portable_hint_steamdeck'
        : 'main_game_detail_portable_hint';

  return (
    <div className="download-hero-box">
      <div className="download-hero-box__row">
        {isMissing ? (
          <AppButton
            variant="primary"
            size="lg"
            icon="sparkles"
            iconSize="18px"
            loading={buildAction === 'target'}
            disabled={isWorking || buildAction !== undefined}
            data-testid={RecompilerrTestTags.MAIN_GAME_DETAIL_BTN_COMPILE_TARGET}
            onClick={() => onCompileTarget(selectedOs)}
          >
            <span>{t(COMPILE_LABEL_KEYS[selectedOs])}</span>
          </AppButton>
        ) : (
          <AppButton
            variant="download"
            size="lg"
            icon="download"
            iconSize="18px"
            data-testid={RecompilerrTestTags.MAIN_GAME_DETAIL_BTN_DOWNLOAD}
            onClick={() => onDownload(selectedOs)}
          >
            <span>{t(downloadLabelKey)}</span>
          </AppButton>
        )}

        {canExportCloud && !isMissing ? (
          <AppButton
            variant="secondary"
            size="lg"
            icon="cloud"
            iconSize="18px"
            loading={isExportingCloud}
            data-testid={RecompilerrTestTags.MAIN_GAME_DETAIL_BTN_EXPORT_CLOUD}
            onClick={() => onExportCloud(selectedOs)}
          >
            <span>{t('main_game_detail_export_cloud')}</span>
          </AppButton>
        ) : null}

        {missingOs.length > 1 ? (
          <AppButton
            variant="secondary"
            size="lg"
            icon="sparkles"
            iconSize="18px"
            loading={buildAction === 'missing'}
            disabled={isWorking || buildAction !== undefined}
            data-testid={RecompilerrTestTags.MAIN_GAME_DETAIL_BTN_COMPILE_MISSING}
            onClick={onCompileMissing}
          >
            <span>{t('main_game_detail_compile_missing')}</span>
          </AppButton>
        ) : null}

        <div
          className="segmented"
          role="group"
          aria-label={t('main_game_detail_target_os_aria')}
        >
          {BUILDABLE_OS.map((os) => {
            const missing = missingOs.includes(os);
            return (
              <button
                key={os}
                type="button"
                className={`segmented__btn ${missing ? 'segmented__btn--pending' : ''}`}
                aria-pressed={selectedOs === os}
                disabled={!missing && !game.os_ready?.[os]}
                title={missing ? t('main_game_detail_os_pending') : undefined}
                data-testid={`${RecompilerrTestTags.MAIN_GAME_DETAIL_OS_PREFIX}${os}`}
                onClick={() => setSelectedOs(os)}
              >
                <AppIcon name={os} size="13px" />
                <span>{t(`common_os_${os}`)}</span>
              </button>
            );
          })}
          <button
            type="button"
            className="segmented__btn"
            aria-pressed="false"
            disabled
            title={t('common_coming_soon')}
          >
            <AppIcon name="macos" size="13px" />
            <span>{t('common_os_macos')}</span>
          </button>
        </div>
      </div>
      <div className="od-field" style={{ '--od-gap': '2px' } as React.CSSProperties}>
        <span className="t-mono" style={{ color: 'var(--text-primary)' }}>
          {isMissing
            ? t('main_game_detail_os_pending')
            : t(summaryKey, { size: sizeLabel, date: buildDate })}
        </span>
        <span className="t-caption">
          {t(isMissing ? 'main_game_detail_compile_hint' : hintKey)}
          {!isMissing && matchingBuild?.encrypted
            ? ` ${t('main_game_detail_build_encrypted_hint')}`
            : null}
        </span>
        {creditRepo ? (
          <button
            type="button"
            className="hero-upstream-credit"
            data-testid={RecompilerrTestTags.MAIN_GAME_DETAIL_HERO_CREDIT}
            onClick={onScrollToShowcase}
          >
            <AppIcon name="bookOpen" size="13px" />
            <span>
              {creditAuthor
                ? t('main_game_detail_hero_credit_with_author', {
                    repo: creditRepo.name,
                    author: `@${creditAuthor}`,
                  })
                : t('main_game_detail_hero_credit_repo', { repo: creditRepo.name })}
            </span>
          </button>
        ) : null}
      </div>
    </div>
  );
}
