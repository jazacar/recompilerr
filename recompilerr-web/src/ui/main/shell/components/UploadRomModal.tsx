import { useEffect, useRef, useState } from 'react';
import type { ChangeEvent, DragEvent } from 'react';
import type { CloudFileEntry } from '../../../../data/model/CloudFileEntry';
import type { CloudImport } from '../../../../data/model/CloudImport';
import type { ConsoleInfo } from '../../../../data/model/ConsoleInfo';
import { useAppContainer } from '../../../../di/useAppContainer';
import { ApiError } from '../../../../data/remote/ApiError';
import { useErrorMessage } from '../../../../i18n/useErrorMessage';
import { useI18n } from '../../../../i18n/useI18n';
import { FormatHelper } from '../../../../util/FormatHelper';
import { RecompilerrTestTags } from '../../../../util/RecompilerrTestTags';
import { useCloudImports } from '../../../app/useCloudImports';
import { usePendingActions } from '../../../app/usePendingActions';
import { useStorageMode } from '../../../app/useStorageMode';
import { useUpload } from '../../../app/useUpload';
import { AppButton } from '../../../components/AppButton';
import { AppDialog } from '../../../components/AppDialog';
import { AppIcon } from '../../../components/AppIcon';
import { ProgressBar } from '../../../components/ProgressBar';
import { useToast } from '../../../components/useToast';
import { useConsoleCheck } from '../useConsoleCheck';
import { CloudRomPicker } from './CloudRomPicker';
import { RecentCloudImports } from './RecentCloudImports';
import { UploadConsoleField } from './UploadConsoleField';

/** Default limit of a file in common WebDAV servers, such as Nextcloud with Apache. */
const COMMON_WEBDAV_LIMIT = 1024 ** 3;

function isZipFileName(name: string): boolean {
  return name.trim().toLowerCase().endsWith('.zip');
}

export function UploadRomModal() {
  const { gameRepository } = useAppContainer();
  const { isCloud, isWebdav, cloudConnected, providerName, encryptsFiles } = useStorageMode();
  const { followImport, refreshImports, consoleQuestion, askConsole } = useCloudImports();
  const { showToast } = useToast();
  const {
    modalOpen,
    activeUpload,
    openModal,
    closeModal,
    minimizeUpload,
    startUpload,
    pauseUpload,
    resumeUpload,
    cancelUpload,
    notifyGameImported,
  } = useUpload();
  const { t } = useI18n();
  const errorMessage = useErrorMessage();

  const [consoles, setConsoles] = useState<ConsoleInfo[]>([]);
  /** Null until the user touches the list: then the detected console is selected. */
  const [chosenConsole, setChosenConsole] = useState<string | null>(null);
  const [choiceKept, setChoiceKept] = useState(false);
  /** The server had the file of the cloud, and could not tell its console. */
  const [autoFailed, setAutoFailed] = useState(false);
  const localCheck = useConsoleCheck();
  const cloudCheck = useConsoleCheck();
  const [chosenSource, setChosenSource] = useState<'local' | 'cloud'>('local');
  const sourceMode = isCloud ? chosenSource : 'local';
  const [selectedFile, setSelectedFile] = useState<File | null>(null);
  const [selectedCloudFile, setSelectedCloudFile] = useState<CloudFileEntry | null>(null);
  const [gameName, setGameName] = useState('');
  const [autoRecompile, setAutoRecompile] = useState(true);
  const [isDragOver, setIsDragOver] = useState(false);
  const { pendingAction, run } = usePendingActions();
  const starting = pendingAction('start') !== undefined;
  const [startError, setStartError] = useState<string | null>(null);
  /** The name and the search of each import, for when it needs its console. */
  const importOptionsRef = useRef(new Map<string, { gameName: string; autoRecompile: boolean }>());
  const { check: checkCloudFile } = cloudCheck;

  // An import ended without knowing the console, when this dialog was already closed
  useEffect(() => {
    if (!consoleQuestion) return;
    const { file_id, file_name, size_bytes } = consoleQuestion;
    const options = importOptionsRef.current.get(file_id);
    askConsole(null);
    setChosenSource('cloud');
    setSelectedCloudFile({
      id: file_id,
      name: file_name,
      is_folder: false,
      size_bytes: size_bytes ?? 0,
      mime_type: 'application/zip',
    });
    setGameName(options?.gameName ?? '');
    if (options) setAutoRecompile(options.autoRecompile);
    setChosenConsole(null);
    setChoiceKept(false);
    setAutoFailed(true);
    setStartError(t('common_error_console_undetermined'));
    void checkCloudFile(file_name);
    openModal();
  }, [askConsole, checkCloudFile, consoleQuestion, openModal, t]);

  useEffect(() => {
    if (!modalOpen) return;
    let active = true;
    void gameRepository
      .listConsoles()
      .then((list) => {
        if (!active) return;
        setConsoles(list);
      })
      .catch(() => {
        // Fallback default console list handled gracefully below
      });
    return () => {
      active = false;
    };
  }, [modalOpen, gameRepository]);

  const { checking, detection } = sourceMode === 'cloud' ? cloudCheck : localCheck;
  const isAvailable = (id: string) =>
    consoles.length > 0
      ? consoles.some((c) => c.id === id && c.enabled && !c.future)
      : id === 'switch' || id === 'switch2';
  const detected = detection?.unsupported_format ? null : (detection?.console_id ?? null);
  const suggestion = detected && isAvailable(detected) ? detected : null;
  const isUnsupported = Boolean(detection?.unsupported_format || (detected && !suggestion));
  // Only the server can look inside a file of the cloud
  const canDetectLater =
    sourceMode === 'cloud' && detection !== null && !isUnsupported && !autoFailed;
  let selectedConsole = chosenConsole;
  if (selectedConsole === null) {
    if (canDetectLater) selectedConsole = 'auto';
    else if (detection || autoFailed) selectedConsole = suggestion ?? '';
    else selectedConsole = consoles.find((c) => c.enabled)?.id ?? 'switch';
  }
  const hasNoGame = detection?.has_game === false;

  const handleConsoleChosen = (id: string) => {
    setChosenConsole(id === 'auto' ? null : id);
    setChoiceKept(false);
  };

  const handleClose = () => {
    setChosenConsole(null);
    setChoiceKept(false);
    closeModal();
  };

  const handleFilePicked = (file: File | null) => {
    setChoiceKept(false);
    if (file && !isZipFileName(file.name)) {
      setSelectedFile(null);
      localCheck.clear();
      setStartError(t('main_upload_error_not_zip'));
      return;
    }
    setSelectedFile(file);
    setStartError(null);
    if (file) void localCheck.check(file.name, file);
    else localCheck.clear();
  };

  const handleCloudFilePicked = (file: CloudFileEntry | null) => {
    setChoiceKept(false);
    setAutoFailed(false);
    if (file && !isZipFileName(file.name)) {
      setSelectedCloudFile(null);
      cloudCheck.clear();
      setStartError(t('main_upload_error_not_zip'));
      return;
    }
    setSelectedCloudFile(file);
    setStartError(null);
    if (file) void cloudCheck.check(file.name);
    else cloudCheck.clear();
  };

  const handleInputChange = (ev: ChangeEvent<HTMLInputElement>) => {
    handleFilePicked(ev.target.files?.[0] ?? null);
    // Lets the same file be picked again after it was rejected or replaced.
    ev.target.value = '';
  };

  const handleDragOver = (ev: DragEvent<HTMLLabelElement>) => {
    ev.preventDefault();
    setIsDragOver(true);
  };

  const handleDragLeave = () => {
    setIsDragOver(false);
  };

  const handleDrop = (ev: DragEvent<HTMLLabelElement>) => {
    ev.preventDefault();
    setIsDragOver(false);
    handleFilePicked(ev.dataTransfer.files?.[0] ?? null);
  };

  const showEndedImport = async ({ game_id, file_name }: CloudImport) => {
    // Without its game, the import still ended well
    const game = game_id ? await gameRepository.getGame(game_id).catch(() => null) : null;
    showToast(t('main_upload_cloud_toast_imported', { title: game?.title ?? file_name }), 'success');
    if (game) notifyGameImported(game);
    else closeModal();
  };

  const handleStart = async () => {
    if (sourceMode === 'cloud') {
      if (!selectedCloudFile) return;
      setStartError(null);
      try {
        const created = await gameRepository.importRomFromCloud({
          file_id: selectedCloudFile.id,
          file_name: selectedCloudFile.name,
          console_id: selectedConsole,
          game_name: gameName.trim() || undefined,
          auto_recompile: autoRecompile,
          background: true,
        });
        importOptionsRef.current.set(selectedCloudFile.id, { gameName, autoRecompile });
        setSelectedCloudFile(null);
        cloudCheck.clear();
        setAutoFailed(false);
        setChosenConsole(null);
        setGameName('');
        if ('file_id' in created) {
          followImport(created);
          // It can have ended already: the server keeps the result that nobody received
          if (created.status === 'completed') {
            await showEndedImport(created);
            return;
          }
          closeModal();
          // The panel says why it failed
          if (created.status === 'running') {
            showToast(t('main_upload_import_toast_started'), 'info');
          }
          return;
        }
        if (created.console_warning) {
          showToast(t('main_upload_toast_console_warning', { title: created.title }), 'warning');
        } else {
          showToast(t('main_upload_cloud_toast_imported', { title: created.title }), 'success');
        }
        notifyGameImported(created);
      } catch (err) {
        if (err instanceof ApiError && err.code === 'cloud_import_running') {
          // It goes on in the server, so it is not a failure
          refreshImports();
          closeModal();
          showToast(errorMessage(err), 'info');
          return;
        }
        if (err instanceof ApiError && err.code === 'console_undetermined') setAutoFailed(true);
        setStartError(errorMessage(err, 'main_upload_error_failed'));
      }
      return;
    }

    if (!selectedFile) return;
    setStartError(null);
    try {
      await startUpload({
        file: selectedFile,
        consoleId: selectedConsole,
        gameName,
        autoRecompile,
      });
      setSelectedFile(null);
      localCheck.clear();
      setChosenConsole(null);
      setGameName('');
    } catch (err) {
      setStartError(errorMessage(err, 'main_upload_error_failed'));
    }
  };

  if (activeUpload) {
    const pct =
      activeUpload.total_bytes > 0
        ? Math.min(100, Math.round((activeUpload.uploaded_bytes / activeUpload.total_bytes) * 100))
        : 0;

    return (
      <AppDialog
        open={modalOpen}
        title={t('main_upload_title')}
        closedby="any"
        onClose={minimizeUpload}
        testId={RecompilerrTestTags.MODAL_UPLOAD_DIALOG}
        footer={
          <>
            <AppButton
              variant="danger"
              size="sm"
              onClick={() => void cancelUpload()}
              disabled={activeUpload.completing}
              loading={activeUpload.canceling}
            >
              <span>{t('common_cancel')}</span>
            </AppButton>
            <AppButton
              variant="secondary"
              icon={activeUpload.paused ? 'play' : 'pause'}
              iconSize="15px"
              disabled={activeUpload.completing || activeUpload.canceling}
              onClick={activeUpload.paused ? resumeUpload : pauseUpload}
            >
              <span>{activeUpload.paused ? t('common_resume') : t('common_pause')}</span>
            </AppButton>
            <AppButton
              variant="primary"
              icon="minimize"
              iconSize="15px"
              autoFocus
              onClick={minimizeUpload}
            >
              <span>{t('main_upload_continue_bg')}</span>
            </AppButton>
          </>
        }
      >
        <div
          className="panel-card panel-card--compact od-stack"
          style={{ '--od-gap': '12px', background: 'var(--bg-elevated)' } as React.CSSProperties}
        >
          <div className="od-row" style={{ '--od-gap': '12px' } as React.CSSProperties}>
            <div className="empty-state__icon" style={{ width: '44px', height: '44px' }}>
              <AppIcon name="fileArchive" size="22px" />
            </div>
            <div className="od-field od-fill">
              <span className="t-title od-truncate">{activeUpload.file_name}</span>
              <span className="t-mono" style={{ fontSize: '0.75rem', color: 'var(--text-secondary)' }}>
                {`${FormatHelper.formatBytes(activeUpload.uploaded_bytes)} / ${FormatHelper.formatBytes(activeUpload.total_bytes)} · ${pct}%`}
              </span>
            </div>
            <span
              className="status-badge"
              data-tone={activeUpload.paused ? 'update' : 'working'}
            >
              {activeUpload.completing
                ? t(isCloud ? 'main_upload_completing_cloud_badge' : 'main_upload_completing')
                : activeUpload.paused
                  ? t('main_upload_paused')
                  : FormatHelper.formatSpeed(activeUpload.speed_bytes_per_sec)}
            </span>
          </div>

          <ProgressBar
            value={pct}
            thick
            indeterminate={activeUpload.completing}
            ariaLabel={activeUpload.file_name}
          />

          {activeUpload.completing && isCloud ? (
            <span className="t-caption">{t('main_upload_completing_cloud_hint', { provider: providerName })}</span>
          ) : null}

          <div className="upload-widget__stats">
            <span>
              {t('main_upload_chunk_label', {
                size: FormatHelper.formatBytes(activeUpload.chunk_size),
              })}
            </span>
            <span className="od-nowrap">
              {t('main_upload_remaining', {
                eta: activeUpload.paused || activeUpload.completing ? '—' : FormatHelper.formatEta(activeUpload.eta_seconds),
              })}
            </span>
          </div>

          {activeUpload.error ? (
            <div className="info-banner info-banner--error" role="alert" style={{ padding: '10px 12px' }}>
              <span className="t-caption" style={{ color: 'var(--status-error-text)' }}>
                {activeUpload.error}
              </span>
            </div>
          ) : null}
        </div>
      </AppDialog>
    );
  }

  const hasFile =
    sourceMode === 'cloud' ? Boolean(selectedCloudFile && cloudConnected) : Boolean(selectedFile);
  const canSubmit = hasFile && !checking && !hasNoGame && selectedConsole !== '';
  const error = startError ?? (hasNoGame ? t('common_error_zip_without_game') : null);

  return (
    <AppDialog
      open={modalOpen}
      title={t('main_upload_title')}
      closedby="any"
      onClose={handleClose}
      testId={RecompilerrTestTags.MODAL_UPLOAD_DIALOG}
      footer={
        <>
          <AppButton variant="ghost" onClick={handleClose} disabled={starting}>
            <span>{t('common_cancel')}</span>
          </AppButton>
          <AppButton
            variant="primary"
            icon={sourceMode === 'cloud' ? 'cloud' : 'upload'}
            iconSize="15px"
            disabled={!canSubmit}
            loading={starting}
            data-testid={
              sourceMode === 'cloud'
                ? RecompilerrTestTags.MODAL_UPLOAD_CLOUD_IMPORT_BTN
                : undefined
            }
            onClick={() => void run('start', 'start', handleStart)}
          >
            <span>
              {sourceMode === 'cloud'
                ? t('main_upload_cloud_btn_import')
                : t('main_upload_btn_start')}
            </span>
          </AppButton>
        </>
      }
    >
      {error ? (
        <div className="info-banner info-banner--error" role="alert" style={{ padding: '10px 12px' }}>
          <span className="od-row">
            <AppIcon name="alertCircle" size="16px" />
            <span>{error}</span>
          </span>
        </div>
      ) : null}

      <UploadConsoleField
        consoles={consoles}
        value={selectedConsole}
        isChosen={chosenConsole !== null}
        canDetectLater={canDetectLater}
        checking={checking}
        detection={detection}
        suggestion={suggestion}
        choiceKept={choiceKept}
        onChoose={handleConsoleChosen}
        onKeep={() => setChoiceKept(true)}
      />

      {isCloud ? (
        <>
          <div
            className="info-banner info-banner--info"
            data-testid={RecompilerrTestTags.MODAL_UPLOAD_CLOUD_HINT}
          >
            <div className="od-row" style={{ '--od-gap': '10px' } as React.CSSProperties}>
              <AppIcon name="cloud" size="18px" />
              <span className="t-caption od-fill">
                {t(
                  encryptsFiles ? 'main_upload_cloud_stored_hint' : 'main_upload_cloud_stored_plain_hint',
                  { provider: providerName },
                )}
              </span>
            </div>
          </div>
          <div className="form-field">
            <span className="form-label">{t('main_upload_source_label')}</span>
            <div className="segmented" role="group" aria-label={t('main_upload_source_label')}>
              <button
                type="button"
                className="segmented__btn od-fill"
                aria-pressed={sourceMode === 'local'}
                data-testid={RecompilerrTestTags.MODAL_UPLOAD_SOURCE_LOCAL}
                onClick={() => {
                  setChosenSource('local');
                  setStartError(null);
                }}
              >
                <AppIcon name="upload" size="14px" />
                <span>{t('main_upload_source_local')}</span>
              </button>
              <button
                type="button"
                className="segmented__btn od-fill"
                aria-pressed={sourceMode === 'cloud'}
                data-testid={RecompilerrTestTags.MODAL_UPLOAD_SOURCE_CLOUD}
                onClick={() => {
                  setChosenSource('cloud');
                  setStartError(null);
                }}
              >
                <AppIcon name="cloud" size="14px" />
                <span>{t('main_upload_source_cloud')}</span>
              </button>
            </div>
          </div>
        </>
      ) : null}

      {sourceMode === 'local' ? (
        <label
          className={`dropzone ${isDragOver ? 'is-dragover' : ''}`}
          htmlFor="upload-file-input"
          onDragOver={handleDragOver}
          onDragLeave={handleDragLeave}
          onDrop={handleDrop}
        >
          <span style={{ color: 'var(--brand-text)' }}>
            <AppIcon name="upload" size="28px" />
          </span>
          <span className="t-title" style={{ fontSize: '0.9375rem' }}>
            {selectedFile ? selectedFile.name : t('main_upload_drop_title')}
          </span>
          <span className="t-caption">
            {selectedFile
              ? FormatHelper.formatBytes(selectedFile.size)
              : t('main_upload_drop_sub')}
          </span>
          <input
            id="upload-file-input"
            type="file"
            accept=".zip"
            className="visually-hidden"
            data-testid={RecompilerrTestTags.MODAL_UPLOAD_FILE_INPUT}
            onChange={handleInputChange}
          />
        </label>
      ) : cloudConnected ? (
        <>
          <RecentCloudImports />
          <CloudRomPicker selectedFile={selectedCloudFile} onSelectFile={handleCloudFilePicked} />
          {isWebdav ? (
            <span className="t-caption">
              {t(encryptsFiles ? 'main_upload_import_hint_encrypted' : 'main_upload_import_hint_plain')}
            </span>
          ) : null}
        </>
      ) : (
        <div className="info-banner" role="status">
          <div className="od-row" style={{ '--od-gap': '10px' } as React.CSSProperties}>
            <AppIcon name="cloud" size="18px" />
            <span className="t-caption">{t('main_upload_cloud_not_connected')}</span>
          </div>
        </div>
      )}

      {sourceMode === 'local' && isWebdav && selectedFile && selectedFile.size > COMMON_WEBDAV_LIMIT ? (
        <div
          className="info-banner"
          role="status"
          data-testid={RecompilerrTestTags.MODAL_UPLOAD_LIMIT_HINT}
        >
          <span className="t-caption" style={{ color: 'var(--text-primary)' }}>
            {t(encryptsFiles ? 'main_upload_limit_hint_encrypted' : 'main_upload_limit_hint')}
          </span>
        </div>
      ) : null}

      <div className="form-field">
        <label className="form-label" htmlFor="upload-name-input">
          {t('main_upload_game_name_label')}
        </label>
        <span id="upload-name-hint" className="form-hint">
          {t('main_upload_game_name_hint')}
        </span>
        <input
          id="upload-name-input"
          className="form-input"
          type="text"
          aria-describedby="upload-name-hint"
          placeholder={t('main_upload_game_name_placeholder')}
          value={gameName}
          onChange={(e) => setGameName(e.target.value)}
        />
      </div>

      <label className="rec-switch">
        <input
          type="checkbox"
          checked={autoRecompile}
          onChange={(e) => setAutoRecompile(e.target.checked)}
        />
        <span className="t-caption" style={{ color: 'var(--text-primary)' }}>
          {t('main_upload_auto_recompile')}
        </span>
      </label>
    </AppDialog>
  );
}
