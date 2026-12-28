import { useCallback, useEffect, useState } from 'react';
import type { CloudFileEntry } from '../../../../data/model/CloudFileEntry';
import type { CloudOAuthMode } from '../../../../data/model/CloudOAuthMode';
import { useAppContainer } from '../../../../di/useAppContainer';
import { useErrorMessage } from '../../../../i18n/useErrorMessage';
import { useI18n } from '../../../../i18n/useI18n';
import { FormatHelper } from '../../../../util/FormatHelper';
import { GooglePickerHelper } from '../../../../util/GooglePickerHelper';
import { RecompilerrTestTags } from '../../../../util/RecompilerrTestTags';
import { useRequestOrder } from '../../../app/useRequestOrder';
import { useStorageMode } from '../../../app/useStorageMode';
import { AppButton } from '../../../components/AppButton';
import { AppIcon } from '../../../components/AppIcon';
import { CloudFilesSkeleton } from './CloudFilesSkeleton';

interface FolderCrumb {
  id?: string;
  name: string;
}

export function CloudRomPicker({
  selectedFile,
  onSelectFile,
}: {
  selectedFile: CloudFileEntry | null;
  onSelectFile: (file: CloudFileEntry | null) => void;
}) {
  const { settingsRepository } = useAppContainer();
  const { t } = useI18n();
  const describeError = useErrorMessage();
  const startRequest = useRequestOrder();
  // WebDAV searches only in one folder, and Google Drive in all of them
  const { isWebdav } = useStorageMode();

  const [breadcrumbs, setBreadcrumbs] = useState<FolderCrumb[]>([
    { id: undefined, name: t('main_upload_cloud_root') },
  ]);
  const [searchQuery, setSearchQuery] = useState('');
  const [appliedQuery, setAppliedQuery] = useState('');
  const [entries, setEntries] = useState<CloudFileEntry[]>([]);
  const [isLoading, setIsLoading] = useState(true);
  const [errorMessage, setErrorMessage] = useState<string | null>(null);
  const [pickerAvailable, setPickerAvailable] = useState(false);
  const [oauthMode, setOAuthMode] = useState<CloudOAuthMode>('custom');
  const [pickerOpening, setPickerOpening] = useState(false);

  const currentFolder = breadcrumbs[breadcrumbs.length - 1];

  useEffect(() => {
    let active = true;
    void settingsRepository
      .getCloudStatus({ background: true })
      .then((status) => {
        if (!active) return;
        setPickerAvailable(Boolean(status.picker_available));
        setOAuthMode(status.oauth_mode ?? 'custom');
      })
      .catch(() => {
        // Optional metadata; folder browsing still works below
      });
    return () => {
      active = false;
    };
  }, [settingsRepository]);

  const loadFiles = useCallback(async () => {
    const isCurrent = startRequest('files');
    setIsLoading(true);
    setErrorMessage(null);
    try {
      const list = await settingsRepository.listCloudFiles(
        appliedQuery.trim() && !isWebdav ? undefined : currentFolder?.id,
        appliedQuery.trim() || undefined,
      );
      if (!isCurrent()) return;
      setEntries(list);
      setIsLoading(false);
    } catch (err) {
      if (!isCurrent()) return;
      setErrorMessage(describeError(err));
      setEntries([]);
      setIsLoading(false);
    }
  }, [appliedQuery, currentFolder?.id, describeError, isWebdav, settingsRepository, startRequest]);

  useEffect(() => {
    void loadFiles();
  }, [loadFiles]);

  const handleOpenGooglePicker = async () => {
    setPickerOpening(true);
    setErrorMessage(null);
    try {
      const session = await settingsRepository.createCloudPickerSession();
      const picked = await GooglePickerHelper.pickRomFile(session);
      if (picked) {
        onSelectFile(picked);
      }
    } catch (err) {
      setErrorMessage(describeError(err, 'main_upload_cloud_picker_error'));
    } finally {
      setPickerOpening(false);
    }
  };

  const handleOpenFolder = (folder: CloudFileEntry) => {
    setAppliedQuery('');
    setSearchQuery('');
    setBreadcrumbs((prev) => [...prev, { id: folder.id, name: folder.name }]);
  };

  const handleGoUp = () => {
    if (breadcrumbs.length <= 1) return;
    setBreadcrumbs((prev) => prev.slice(0, -1));
  };

  const selectedOutsideList =
    selectedFile !== null && !entries.some((entry) => entry.id === selectedFile.id);

  return (
    <div className="od-stack" style={{ '--od-gap': '10px' } as React.CSSProperties}>
      {pickerAvailable ? (
        <div
          className="info-banner od-stack"
          style={{ '--od-gap': '8px', padding: '12px' } as React.CSSProperties}
        >
          <div
            className="od-row"
            style={{ justifyContent: 'space-between', flexWrap: 'wrap', '--od-gap': '8px' } as React.CSSProperties}
          >
            <span className="t-caption" style={{ color: 'var(--text-primary)' }}>
              {oauthMode === 'broker'
                ? t('main_upload_cloud_picker_drive_file_hint')
                : t('main_upload_cloud_picker_hint')}
            </span>
            <AppButton
              variant="secondary"
              size="sm"
              icon="cloud"
              iconSize="14px"
              loading={pickerOpening}
              data-testid={RecompilerrTestTags.MODAL_UPLOAD_CLOUD_PICKER_BTN}
              onClick={() => void handleOpenGooglePicker()}
            >
              <span>{t('main_upload_cloud_picker_btn')}</span>
            </AppButton>
          </div>
          {selectedOutsideList && selectedFile ? (
            <div
              className="od-row"
              data-testid={RecompilerrTestTags.MODAL_UPLOAD_CLOUD_PICKER_SELECTED}
              style={{ justifyContent: 'space-between', '--od-gap': '8px' } as React.CSSProperties}
            >
              <span className="od-row od-fill" style={{ '--od-gap': '8px', minWidth: 0 } as React.CSSProperties}>
                <AppIcon name="fileArchive" size="15px" />
                <span className="t-body od-truncate">{selectedFile.name}</span>
                {selectedFile.size_bytes > 0 ? (
                  <span className="t-mono t-caption od-nowrap">
                    {FormatHelper.formatBytes(selectedFile.size_bytes)}
                  </span>
                ) : null}
              </span>
              <AppButton
                variant="ghost"
                size="sm"
                icon="x"
                iconSize="13px"
                aria-label={t('common_close')}
                onClick={() => onSelectFile(null)}
              >
                <span>{t('common_clear')}</span>
              </AppButton>
            </div>
          ) : null}
        </div>
      ) : null}

      <div className="od-row" style={{ '--od-gap': '8px' } as React.CSSProperties}>
        <input
          type="search"
          className="form-input od-fill"
          placeholder={t(
            isWebdav ? 'main_upload_cloud_search_folder' : 'main_upload_cloud_search_placeholder',
          )}
          data-testid={RecompilerrTestTags.MODAL_UPLOAD_CLOUD_SEARCH_INPUT}
          value={searchQuery}
          onChange={(e) => setSearchQuery(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === 'Enter') {
              e.preventDefault();
              setAppliedQuery(searchQuery);
            }
          }}
        />
        <AppButton
          variant="secondary"
          size="sm"
          icon="search"
          iconSize="14px"
          loading={isLoading}
          data-testid={RecompilerrTestTags.MODAL_UPLOAD_CLOUD_SEARCH_BTN}
          onClick={() => setAppliedQuery(searchQuery)}
        >
          <span>{t('common_search')}</span>
        </AppButton>
      </div>

      <div
        className="od-row"
        style={{ justifyContent: 'space-between', flexWrap: 'wrap', '--od-gap': '8px' } as React.CSSProperties}
      >
        <span className="t-caption od-truncate">
          {breadcrumbs.map((b) => b.name).join(' / ')}
        </span>
        {breadcrumbs.length > 1 ? (
          <AppButton variant="ghost" size="sm" icon="arrowLeft" iconSize="13px" onClick={handleGoUp}>
            <span>{t('main_upload_cloud_up')}</span>
          </AppButton>
        ) : null}
      </div>

      {errorMessage ? (
        <div className="info-banner info-banner--error" role="alert" style={{ padding: '10px 12px' }}>
          <span className="t-caption" style={{ color: 'var(--status-error-text)' }}>
            {errorMessage}
          </span>
        </div>
      ) : null}

      {isLoading ? (
        <CloudFilesSkeleton />
      ) : (
        <div className="cloud-file-list" role="listbox" aria-label={t('main_upload_source_cloud')}>
          {entries.length === 0 ? (
            <div style={{ padding: '18px 14px' }}>
              <span className="t-caption">{t('main_upload_cloud_empty')}</span>
            </div>
          ) : (
            entries.map((entry) => {
              const isSelected = !entry.is_folder && selectedFile?.id === entry.id;
              return (
                <button
                  key={entry.id}
                  type="button"
                  role="option"
                  aria-selected={isSelected}
                  className="cloud-file-item"
                  data-testid={`${RecompilerrTestTags.MODAL_UPLOAD_CLOUD_FILE_PREFIX}${entry.id}`}
                  onClick={() => {
                    if (entry.is_folder) {
                      handleOpenFolder(entry);
                    } else {
                      onSelectFile(entry);
                    }
                  }}
                >
                  <span className="od-row od-fill" style={{ '--od-gap': '10px', minWidth: 0 } as React.CSSProperties}>
                    <AppIcon name={entry.is_folder ? 'folder' : 'fileArchive'} size="16px" />
                    <span className="t-body od-truncate">{entry.name}</span>
                  </span>
                  <span className="t-mono t-caption od-nowrap">
                    {entry.is_folder
                      ? t('main_upload_cloud_folder_badge')
                      : FormatHelper.formatBytes(entry.size_bytes)}
                  </span>
                </button>
              );
            })
          )}
        </div>
      )}

      <div className="od-row" style={{ '--od-gap': '8px', alignItems: 'flex-start' } as React.CSSProperties}>
        <AppIcon name="lock" size="14px" />
        <span className="t-caption">{t('main_upload_cloud_hint_aes')}</span>
      </div>
    </div>
  );
}
