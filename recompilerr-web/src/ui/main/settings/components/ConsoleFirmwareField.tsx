import { useRef, useState } from 'react';
import type { ConsoleInfo } from '../../../../data/model/ConsoleInfo';
import { useI18n } from '../../../../i18n/useI18n';
import { FormatHelper } from '../../../../util/FormatHelper';
import { RecompilerrTestTags } from '../../../../util/RecompilerrTestTags';
import { AppButton } from '../../../components/AppButton';
import { ConfirmDialog } from '../../../components/ConfirmDialog';
import { ProgressBar } from '../../../components/ProgressBar';
import { FirmwareKeysWarning } from './FirmwareKeysWarning';

/** Firmware of a console, which only some games need. */
export function ConsoleFirmwareField({
  consoleInfo,
  uploadPercent,
  isDeleting,
  onUpload,
  onDelete,
}: {
  consoleInfo: ConsoleInfo;
  /** `undefined` while nothing is being uploaded */
  uploadPercent: number | undefined;
  isDeleting: boolean;
  onUpload: (file: File) => void;
  onDelete: () => void;
}) {
  const { t, lang } = useI18n();
  const fileInputRef = useRef<HTMLInputElement>(null);
  const [isConfirming, setIsConfirming] = useState(false);
  const summary = consoleInfo.firmware_summary;
  const isUploading = uploadPercent !== undefined;
  const isChecking = uploadPercent === 100;
  const uploadText = isChecking
    ? t('main_settings_consoles_firmware_checking')
    : t('main_settings_consoles_firmware_uploading', { percent: uploadPercent ?? 0 });

  return (
    <div
      className="od-stack"
      style={{ '--od-gap': '8px', marginTop: '12px' } as React.CSSProperties}
      data-testid={`${RecompilerrTestTags.MAIN_SETTINGS_FIRMWARE_PREFIX}${consoleInfo.id}`}
    >
      {/* First, so that it is between the keys and the firmware */}
      {consoleInfo.firmware_keys?.status === 'mismatch' ? (
        <FirmwareKeysWarning check={consoleInfo.firmware_keys} />
      ) : null}
      <div
        className="od-row"
        style={{ justifyContent: 'space-between', flexWrap: 'wrap', gap: '12px' }}
      >
        <div className="od-field" style={{ flex: '1 1 240px', minWidth: 0 }}>
          <span className="t-title">{t('main_settings_consoles_firmware_title')}</span>
          <span className="t-caption">
            {summary
              ? t('main_settings_consoles_firmware_summary', {
                  files: summary.file_count,
                  size: FormatHelper.formatBytes(summary.size_bytes),
                  date: FormatHelper.formatDateTime(summary.uploaded_at, lang),
                })
              : t('main_settings_consoles_firmware_missing')}
          </span>
          <span className="t-caption">{t('main_settings_consoles_firmware_hint')}</span>
        </div>
        <div className="od-cluster">
          <input
            ref={fileInputRef}
            type="file"
            accept=".zip"
            className="visually-hidden"
            aria-label={t('main_settings_consoles_firmware_file_aria', {
              console: consoleInfo.name,
            })}
            onChange={(ev) => {
              const file = ev.target.files?.[0];
              if (file) onUpload(file);
              ev.target.value = '';
            }}
          />
          <AppButton
            variant="secondary"
            size="sm"
            icon="upload"
            iconSize="14px"
            loading={isUploading}
            disabled={isDeleting}
            onClick={() => fileInputRef.current?.click()}
          >
            <span>
              {summary
                ? t('main_settings_consoles_firmware_replace')
                : t('main_settings_consoles_firmware_upload')}
            </span>
          </AppButton>
          {summary ? (
            <AppButton
              variant="danger"
              size="sm"
              loading={isDeleting}
              disabled={isUploading}
              onClick={() => setIsConfirming(true)}
            >
              <span>{t('main_settings_consoles_firmware_delete')}</span>
            </AppButton>
          ) : null}
        </div>
      </div>
      {isUploading ? (
        <>
          <ProgressBar value={uploadPercent} indeterminate={isChecking} ariaLabel={uploadText} />
          <span className="t-caption">{uploadText}</span>
        </>
      ) : null}
      <ConfirmDialog
        open={isConfirming}
        title={t('main_settings_consoles_firmware_delete_title', { console: consoleInfo.name })}
        message={t('main_settings_consoles_firmware_delete_desc')}
        confirmLabel={t('common_delete')}
        onCancel={() => setIsConfirming(false)}
        onConfirm={() => {
          setIsConfirming(false);
          onDelete();
        }}
      />
    </div>
  );
}
