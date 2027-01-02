import type { Game } from '../../../../data/model/Game';
import type { GpuVendor } from '../../../../data/model/GpuVendor';
import type { TargetOsConfig } from '../../../../data/model/TargetOsConfig';
import type { TargetOsId } from '../../../../data/model/TargetOsId';
import { useI18n } from '../../../../i18n/useI18n';
import { ConsoleVisualMap } from '../../../../util/ConsoleVisualMap';
import { FormatHelper } from '../../../../util/FormatHelper';
import { isWaitingForUpload } from '../../../../util/isWaitingForUpload';
import { RecompilerrTestTags } from '../../../../util/RecompilerrTestTags';
import { AppButton } from '../../../components/AppButton';
import { AppIcon } from '../../../components/AppIcon';
import { CoverVisual } from '../../../components/CoverVisual';
import { StatusBadge } from '../../../components/StatusBadge';
import type { GameBuildAction } from '../GameBuildAction';
import { GameDownloadBox } from './GameDownloadBox';

export function GameDetailHero({
  game,
  isAdmin,
  canTriggerJobs,
  canExportCloud,
  isExportingCloud,
  buildAction,
  enabledOs,
  selectedOs,
  onSelectOs,
  selectedGpu,
  onSelectGpu,
  onScrollToShowcase,
  onBack,
  onDownload,
  onExportCloud,
  onRecompile,
  onCompileTarget,
  onCompileMissing,
  onSearch,
  onEdit,
  onDelete,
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
  selectedGpu?: GpuVendor;
  onSelectGpu?: (gpu: GpuVendor) => void;
  onScrollToShowcase?: () => void;
  onBack: () => void;
  onDownload: (targetOs: TargetOsId, gpuVendor?: GpuVendor) => void;
  onExportCloud: (targetOs: TargetOsId, gpuVendor?: GpuVendor) => void;
  onRecompile: (gpuVendor?: GpuVendor) => void;
  onCompileTarget: (targetOs: TargetOsId, gpuVendor?: GpuVendor) => void;
  onCompileMissing: (gpuVendor?: GpuVendor) => void;
  onSearch: () => void;
  onEdit: () => void;
  onDelete: () => void;
}) {
  const { t } = useI18n();
  const coverSrc = FormatHelper.resolveApiUrl(game.cover_url);
  const consoleVisual = ConsoleVisualMap[game.console_id] ?? ConsoleVisualMap.switch;
  const allowJobActions = isAdmin || Boolean(canTriggerJobs);

  return (
    <section className="detail-hero">
      {coverSrc ? (
        <div className="detail-hero__backdrop" aria-hidden="true">
          <img className="detail-hero__backdrop-img" src={coverSrc} alt="" />
          <div className="detail-hero__backdrop-fade" />
        </div>
      ) : null}

      <div className="detail-hero__content">
        <div className="detail-hero__topbar">
          <AppButton
            variant="secondary"
            size="sm"
            icon="arrowLeft"
            iconSize="15px"
            data-testid={RecompilerrTestTags.MAIN_GAME_DETAIL_BTN_BACK}
            onClick={onBack}
          >
            <span>{t('main_game_detail_back')}</span>
          </AppButton>

          {allowJobActions ? (
            <div
              className="od-cluster"
              data-testid={RecompilerrTestTags.MAIN_GAME_DETAIL_ADMIN_ACTIONS}
            >
              <AppButton
                variant="secondary"
                size="sm"
                icon="refresh"
                iconSize="14px"
                loading={buildAction === 'recompile'}
                disabled={buildAction !== undefined}
                data-testid={RecompilerrTestTags.MAIN_GAME_DETAIL_BTN_RECOMPILE}
                onClick={() => onRecompile(selectedGpu)}
              >
                <span>{t('main_game_detail_recompile_now')}</span>
              </AppButton>
              <AppButton
                variant="secondary"
                size="sm"
                icon="radar"
                iconSize="14px"
                loading={buildAction === 'search'}
                disabled={buildAction !== undefined}
                title={t('main_game_detail_search_projects_hint')}
                data-testid={RecompilerrTestTags.MAIN_GAME_DETAIL_BTN_SEARCH}
                onClick={onSearch}
              >
                <span>{t('main_library_search_now')}</span>
              </AppButton>
              {isAdmin ? (
                <>
                  <AppButton
                    variant="secondary"
                    size="sm"
                    icon="edit"
                    iconSize="14px"
                    data-testid={RecompilerrTestTags.MAIN_GAME_DETAIL_BTN_EDIT}
                    onClick={onEdit}
                  >
                    <span>{t('main_game_detail_edit')}</span>
                  </AppButton>
                  <AppButton
                    variant="danger"
                    size="sm"
                    icon="trash"
                    iconSize="14px"
                    data-testid={RecompilerrTestTags.MAIN_GAME_DETAIL_BTN_DELETE}
                    onClick={onDelete}
                  >
                    <span>{t('common_delete')}</span>
                  </AppButton>
                </>
              ) : null}
            </div>
          ) : null}
        </div>

        <div className="detail-hero__grid">
          <div className="detail-hero__poster">
            <CoverVisual game={game} />
          </div>

          <div className="od-stack" style={{ '--od-gap': '12px' } as React.CSSProperties}>
            <div className="od-cluster" style={{ '--od-gap': '8px' } as React.CSSProperties}>
              <span
                className="status-badge"
                style={{
                  color: consoleVisual.accentText,
                  background: consoleVisual.soft,
                  borderColor: `color-mix(in srgb, ${consoleVisual.accent} 35%, transparent)`,
                }}
              >
                <AppIcon name={consoleVisual.icon} size="13px" />
                <span>
                  {ConsoleVisualMap[game.console_id]
                    ? t(ConsoleVisualMap[game.console_id].labelKey)
                    : game.console_id}
                </span>
              </span>
              <span className="t-mono" style={{ color: 'var(--text-secondary)' }}>
                {t('common_title_id_label', { id: game.title_id })}
              </span>
              <StatusBadge status={game.status} isWaitingForUpload={isWaitingForUpload(game)} large />
            </div>

            <h1 className="t-display">{game.title}</h1>

            <GameDownloadBox
              game={game}
              isAdmin={isAdmin}
              canTriggerJobs={allowJobActions}
              canExportCloud={canExportCloud}
              isExportingCloud={isExportingCloud}
              buildAction={buildAction}
              enabledOs={enabledOs}
              selectedOs={selectedOs}
              onSelectOs={onSelectOs}
              selectedGpu={selectedGpu}
              onSelectGpu={onSelectGpu}
              onScrollToShowcase={onScrollToShowcase}
              onDownload={onDownload}
              onExportCloud={onExportCloud}
              onRecompile={onRecompile}
              onCompileTarget={onCompileTarget}
              onCompileMissing={onCompileMissing}
            />
          </div>
        </div>
      </div>
    </section>
  );
}
