import { useCallback, useState } from 'react';
import { useNavigate, useParams } from 'react-router-dom';
import type { Game } from '../../../data/model/Game';
import type { GameBuildArtifact } from '../../../data/model/GameBuildArtifact';
import type { GpuVendor } from '../../../data/model/GpuVendor';
import type { PendingUpload } from '../../../data/model/PendingUpload';
import type { TargetOsId } from '../../../data/model/TargetOsId';
import { useI18n } from '../../../i18n/useI18n';
import { AppLogger } from '../../../util/AppLogger';
import { ClientOsHelper } from '../../../util/ClientOsHelper';
import { osLabelKey } from '../../../util/osLabelKey';
import { RecompilerrTestTags } from '../../../util/RecompilerrTestTags';
import { useSession } from '../../app/useSession';
import { useStorageMode } from '../../app/useStorageMode';
import { AppButton } from '../../components/AppButton';
import { ConfirmDialog } from '../../components/ConfirmDialog';
import { EmptyState } from '../../components/EmptyState';
import { MainRoute } from '../route/MainRoute';
import { BuildHistoryCard } from './components/BuildHistoryCard';
import { EditGameModal } from './components/EditGameModal';
import { GameDetailHero } from './components/GameDetailHero';
import { GameDetailSkeleton } from './components/GameDetailSkeleton';
import { OpenCodeIntelligenceCard } from './components/OpenCodeIntelligenceCard';
import { PendingUploadsCard } from './components/PendingUploadsCard';
import { PipelineCard } from './components/PipelineCard';
import { UpstreamProjectShowcase } from './components/UpstreamProjectShowcase';
import { useGameDetailViewModel } from './useGameDetailViewModel';

const TAG = 'GameDetailScreen';
const DETAIL_OS_OPTIONS = ['windows', 'linux', 'steamdeck'] as const;

function resolveDefaultDetailOs(game: Game): TargetOsId {
  const hasReadyBuild = Boolean(
    game.os_ready?.windows ||
      game.os_ready?.linux ||
      game.os_ready?.steamdeck ||
      game.builds?.length,
  );
  if (hasReadyBuild) {
    return ClientOsHelper.resolvePreferredOs(game, undefined, DETAIL_OS_OPTIONS);
  }

  if (game.platform_repos && game.platform_repos.length > 0) {
    const order = ClientOsHelper.getOsPreferenceOrder(ClientOsHelper.detectClientOs());
    const preferredWithRepo = order.find((os) =>
      game.platform_repos?.some((p) => p.target_os === os && Boolean(p.repo)),
    );
    if (preferredWithRepo) {
      return preferredWithRepo;
    }
    const preferredEntry = order.find((os) =>
      game.platform_repos?.some((p) => p.target_os === os),
    );
    return preferredEntry ?? game.platform_repos[0].target_os;
  }

  return ClientOsHelper.resolvePreferredOs(game, undefined, DETAIL_OS_OPTIONS);
}

export function GameDetailScreen() {
  const { id = '' } = useParams<{ id: string }>();
  AppLogger.trace(TAG, `GameDetailScreen - rendering gameId=${id}`);

  const navigate = useNavigate();
  const { state: sessionState, isAdmin } = useSession();
  const { isCloud } = useStorageMode();
  const { t } = useI18n();

  const handleBackToLibrary = useCallback(() => {
    navigate(MainRoute.Library);
  }, [navigate]);

  const vm = useGameDetailViewModel(id, handleBackToLibrary);
  const [uploadToDelete, setUploadToDelete] = useState<PendingUpload | null>(null);
  const [buildToDelete, setBuildToDelete] = useState<GameBuildArtifact | null>(null);
  const [manualOsSelection, setManualOsSelection] = useState<{
    gameId: string;
    hadBuild: boolean;
    os: TargetOsId;
  } | null>(null);
  const [manualGpuSelection, setManualGpuSelection] = useState<Record<string, GpuVendor>>({});

  const handleSelectOs = useCallback(
    (os: TargetOsId) => {
      const currentGame = vm.state.game;
      if (!currentGame) return;
      setManualOsSelection({
        gameId: currentGame.id,
        hadBuild: currentGame.has_build,
        os,
      });
    },
    [vm.state.game],
  );

  const handleSelectGpu = useCallback(
    (os: TargetOsId, gpu: GpuVendor) => {
      const currentGame = vm.state.game;
      if (!currentGame) return;
      setManualGpuSelection((prev) => ({ ...prev, [`${currentGame.id}:${os}`]: gpu }));
    },
    [vm.state.game],
  );

  const scrollToShowcase = useCallback(() => {
    document
      .getElementById('upstream-project-showcase')
      ?.scrollIntoView({ behavior: 'smooth', block: 'start' });
  }, []);

  if (vm.state.isLoading) {
    return <GameDetailSkeleton isAdmin={isAdmin} />;
  }

  if (!vm.state.game) {
    return (
      <EmptyState
        icon="alertCircle"
        title={t('main_game_detail_error_load')}
        description={vm.state.errorMessage ?? t('common_unknown_error')}
        action={
          <AppButton variant="secondary" icon="arrowLeft" onClick={handleBackToLibrary}>
            <span>{t('main_game_detail_back')}</span>
          </AppButton>
        }
      />
    );
  }

  const game = vm.state.game;
  const canTriggerJobs = isAdmin || sessionState.serverStatus?.ai_config_mode === 'per_user';
  const selectedOs: TargetOsId =
    manualOsSelection &&
    manualOsSelection.gameId === game.id &&
    (manualOsSelection.hadBuild || !game.has_build)
      ? manualOsSelection.os
      : resolveDefaultDetailOs(game);
  const selectedGpu: GpuVendor =
    selectedOs === 'steamdeck'
      ? 'amd_integrated'
      : (manualGpuSelection[`${game.id}:${selectedOs}`] ??
        game.builds?.find((b) => b.target_os === selectedOs && b.is_current && b.gpu_vendor)?.gpu_vendor ??
        'nvidia');

  return (
    <div data-testid={RecompilerrTestTags.MAIN_GAME_DETAIL_SCREEN}>
      {vm.state.needsUserAiSetup ? (
        <div
          className="info-banner info-banner--warning"
          role="alert"
          style={{ marginBottom: '16px', justifyContent: 'space-between', flexWrap: 'wrap', gap: '12px' }}
          data-testid={RecompilerrTestTags.MAIN_GAME_DETAIL_USER_AI_REQUIRED_BANNER}
        >
          <span>{t('main_game_detail_user_ai_required_desc')}</span>
          <AppButton
            variant="secondary"
            size="sm"
            icon="opencode"
            iconSize="14px"
            data-testid={RecompilerrTestTags.MAIN_GAME_DETAIL_USER_AI_SETTINGS_LINK}
            onClick={() => navigate(MainRoute.settingsTabPath('ai'))}
          >
            <span>{t('main_game_detail_user_ai_required_cta')}</span>
          </AppButton>
        </div>
      ) : null}

      <GameDetailHero
        game={game}
        isAdmin={isAdmin}
        canTriggerJobs={canTriggerJobs}
        canExportCloud={isCloud}
        isExportingCloud={vm.isExportingLatest}
        buildAction={vm.buildAction}
        enabledOs={sessionState.serverStatus?.target_os}
        selectedOs={selectedOs}
        onSelectOs={handleSelectOs}
        selectedGpu={selectedGpu}
        onSelectGpu={(gpu) => handleSelectGpu(selectedOs, gpu)}
        onScrollToShowcase={scrollToShowcase}
        onBack={handleBackToLibrary}
        onDownload={(targetOs, gpuVendor) => void vm.downloadBuild(undefined, targetOs, gpuVendor)}
        onExportCloud={(targetOs, gpuVendor) => void vm.exportToCloud(undefined, targetOs, gpuVendor)}
        onRecompile={(gpuVendor) => void vm.triggerRecompile(gpuVendor ? { gpu_vendor: gpuVendor } : {})}
        onCompileTarget={(targetOs, gpuVendor) =>
          void vm.triggerRecompile({
            targets: [targetOs],
            ...(gpuVendor ? { gpu_vendor: gpuVendor } : {}),
          })
        }
        onCompileMissing={(gpuVendor) =>
          void vm.triggerRecompile({
            only_missing: true,
            ...(gpuVendor ? { gpu_vendor: gpuVendor } : {}),
          })
        }
        onSearch={() => void vm.triggerSearch()}
        onEdit={vm.openEditModal}
        onDelete={vm.openDeleteConfirm}
      />

      {game.pending_uploads?.length ? (
        <PendingUploadsCard
          uploads={game.pending_uploads}
          isAdmin={isAdmin}
          isRetrying={vm.isRetryingUploads}
          onRetry={() => void vm.retryUploads()}
          onDelete={setUploadToDelete}
        />
      ) : null}

      <UpstreamProjectShowcase
        game={game}
        isAdmin={isAdmin}
        isRefreshing={vm.isRefreshingProjects}
        selectedOs={selectedOs}
        onSelectOs={handleSelectOs}
        onRefreshProjects={() => void vm.refreshProjects()}
      />

      <div className="detail-sections">
        <div className="od-stack" style={{ '--od-gap': '24px' } as React.CSSProperties}>
          <OpenCodeIntelligenceCard
            game={game}
            isAdmin={isAdmin}
            selectedOs={selectedOs}
            buildAction={vm.buildAction}
            onRecompile={() => void vm.triggerRecompile()}
          />
          <PipelineCard
            game={game}
            isAdmin={isAdmin}
            buildMetrics={vm.state.buildMetrics}
            buildAction={vm.buildAction}
            isOpeningFullLog={vm.isOpeningFullLog}
            quietActive={sessionState.serverStatus?.quiet_active}
            quietResumeTime={sessionState.serverStatus?.quiet_resume_time}
            logsExpanded={vm.state.logsExpanded}
            logsErrorsOnly={vm.state.logsErrorsOnly}
            onToggleLogsExpanded={vm.toggleLogsExpanded}
            onToggleLogsErrorsOnly={vm.toggleLogsErrorsOnly}
            onCopyLogs={vm.copyLogs}
            onDownloadFullLog={() => void vm.downloadFullLog()}
            onRecompile={() => void vm.triggerRecompile()}
            onCancelBuild={vm.openCancelBuildConfirm}
          />
        </div>

        <BuildHistoryCard
          builds={game.builds ?? []}
          canExportCloud={isCloud}
          canDelete={isAdmin}
          isWorking={['searching', 'preparing', 'queued', 'recompiling'].includes(game.status)}
          isExportingArtifact={vm.isExportingArtifact}
          isDeletingArtifact={vm.isDeletingBuild}
          onDownloadArtifact={(artifactId) => void vm.downloadBuild(artifactId)}
          onExportArtifactToCloud={(artifactId) => void vm.exportToCloud(artifactId)}
          onDeleteArtifact={setBuildToDelete}
        />
      </div>

      {isAdmin ? (
        <>
          <EditGameModal
            open={vm.state.editModalOpen}
            game={game}
            consoles={vm.state.consoles}
            isSaving={vm.state.isSavingEdit}
            isFetchingCover={vm.state.isFetchingOnlineCover}
            onClose={vm.closeEditModal}
            onSave={(payload) => void vm.saveEdit(payload)}
            onFetchOnlineCover={() => void vm.fetchOnlineCover()}
          />
          <ConfirmDialog
            open={vm.state.deleteConfirmOpen}
            title={t('main_library_delete_confirm_title', { title: game.title })}
            message={t('main_library_delete_confirm_desc')}
            confirmLabel={t('common_delete')}
            loading={vm.state.isDeleting}
            onCancel={vm.closeDeleteConfirm}
            onConfirm={() => void vm.confirmDelete()}
          />
          <ConfirmDialog
            open={buildToDelete !== null}
            title={t('main_game_detail_delete_build_title')}
            message={t('main_game_detail_delete_build_desc', {
              os: t(osLabelKey(buildToDelete?.target_os ?? 'windows')),
              version: buildToDelete?.version ?? '',
            })}
            confirmLabel={t('common_delete')}
            loading={buildToDelete !== null && vm.isDeletingBuild(buildToDelete.id)}
            onCancel={() => setBuildToDelete(null)}
            onConfirm={() => {
              if (!buildToDelete) return;
              // The dialog of another build can be open when it ends
              void vm
                .deleteBuild(buildToDelete)
                .then(() => setBuildToDelete((open) => (open?.id === buildToDelete.id ? null : open)));
            }}
          />
          <ConfirmDialog
            open={uploadToDelete !== null}
            title={t('main_pending_upload_delete_title')}
            message={t('main_pending_upload_delete_desc')}
            confirmLabel={t('common_delete')}
            loading={vm.isDeletingUpload}
            onCancel={() => setUploadToDelete(null)}
            onConfirm={() => {
              if (!uploadToDelete) return;
              void vm.deleteUpload(uploadToDelete.id).then(() => setUploadToDelete(null));
            }}
          />
          <ConfirmDialog
            open={vm.state.cancelBuildConfirmOpen}
            title={t('main_game_detail_cancel_build_confirm_title', { title: game.title })}
            message={t('main_game_detail_cancel_build_confirm_desc')}
            confirmLabel={t('main_game_detail_cancel_build')}
            loading={vm.state.isCancellingBuild}
            onCancel={vm.closeCancelBuildConfirm}
            onConfirm={() => void vm.confirmCancelBuild()}
          />
        </>
      ) : null}
    </div>
  );
}
