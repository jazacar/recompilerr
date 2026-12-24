import { useEffect, useState } from 'react';
import type { Game } from '../../../../data/model/Game';
import type { TargetOsId } from '../../../../data/model/TargetOsId';
import { useI18n } from '../../../../i18n/useI18n';
import { FormatHelper } from '../../../../util/FormatHelper';
import { RecompilerrTestTags } from '../../../../util/RecompilerrTestTags';
import { AppButton } from '../../../components/AppButton';
import { AppIcon } from '../../../components/AppIcon';

function pickDefaultReadyOs(game: Game): TargetOsId {
  if (game.os_ready?.windows) return 'windows';
  if (game.os_ready?.linux) return 'linux';
  if (game.os_ready?.steamdeck) return 'steamdeck';
  return 'windows';
}

export function GameDownloadBox({
  game,
  isAdmin,
  cloudConnected,
  isExportingCloud,
  onDownload,
  onExportCloud,
  onRecompile,
}: {
  game: Game;
  isAdmin: boolean;
  cloudConnected: boolean;
  isExportingCloud: boolean;
  onDownload: (targetOs: TargetOsId) => void;
  onExportCloud: (targetOs: TargetOsId) => void;
  onRecompile: () => void;
}) {
  const { t, lang } = useI18n();
  const [selectedOs, setSelectedOs] = useState<TargetOsId>(() => pickDefaultReadyOs(game));

  const winReady = Boolean(game.os_ready?.windows);
  const linuxReady = Boolean(game.os_ready?.linux);
  const steamdeckReady = Boolean(game.os_ready?.steamdeck);

  useEffect(() => {
    const isCurrentReady =
      (selectedOs === 'windows' && winReady) ||
      (selectedOs === 'linux' && linuxReady) ||
      (selectedOs === 'steamdeck' && steamdeckReady);
    if (!isCurrentReady) {
      setSelectedOs(pickDefaultReadyOs(game));
    }
  }, [game, linuxReady, selectedOs, steamdeckReady, winReady]);

  const matchingBuild =
    game.builds?.find((b) => b.target_os === selectedOs && b.is_current) ??
    game.builds?.find((b) => b.target_os === selectedOs) ??
    game.builds?.[0];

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
            <span className="t-title">{t('main_game_detail_no_builds')}</span>
            <span className="t-caption">{t(`common_status_${game.status}`)}</span>
          </div>
          {isAdmin ? (
            <AppButton variant="primary" icon="sparkles" onClick={onRecompile}>
              <span>{t('main_game_detail_recompile_now')}</span>
            </AppButton>
          ) : null}
        </div>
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

        {cloudConnected ? (
          <AppButton
            variant="secondary"
            size="lg"
            icon="cloud"
            iconSize="18px"
            loading={isExportingCloud}
            data-testid={RecompilerrTestTags.MAIN_GAME_DETAIL_BTN_EXPORT_CLOUD}
            onClick={() => onExportCloud(selectedOs)}
          >
            <span>
              {isExportingCloud
                ? t('main_game_detail_export_cloud_loading')
                : t('main_game_detail_export_cloud')}
            </span>
          </AppButton>
        ) : null}

        <div
          className="segmented"
          role="group"
          aria-label={t('main_game_detail_target_os_aria')}
        >
          <button
            type="button"
            className="segmented__btn"
            aria-pressed={selectedOs === 'windows'}
            disabled={!winReady}
            data-testid={`${RecompilerrTestTags.MAIN_GAME_DETAIL_OS_PREFIX}windows`}
            onClick={() => setSelectedOs('windows')}
          >
            <AppIcon name="windows" size="13px" />
            <span>{t('common_os_windows')}</span>
          </button>
          <button
            type="button"
            className="segmented__btn"
            aria-pressed={selectedOs === 'linux'}
            disabled={!linuxReady}
            data-testid={`${RecompilerrTestTags.MAIN_GAME_DETAIL_OS_PREFIX}linux`}
            onClick={() => setSelectedOs('linux')}
          >
            <AppIcon name="linux" size="13px" />
            <span>{t('common_os_linux')}</span>
          </button>
          <button
            type="button"
            className="segmented__btn"
            aria-pressed={selectedOs === 'steamdeck'}
            disabled={!steamdeckReady}
            data-testid={`${RecompilerrTestTags.MAIN_GAME_DETAIL_OS_PREFIX}steamdeck`}
            onClick={() => setSelectedOs('steamdeck')}
          >
            <AppIcon name="steamdeck" size="13px" />
            <span>{t('common_os_steamdeck')}</span>
          </button>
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
          {t(summaryKey, { size: sizeLabel, date: buildDate })}
        </span>
        <span className="t-caption">{t(hintKey)}</span>
      </div>
    </div>
  );
}
