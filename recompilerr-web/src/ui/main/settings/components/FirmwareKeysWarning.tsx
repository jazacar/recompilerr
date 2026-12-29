import type { FirmwareKeysCheck } from '../../../../data/model/FirmwareKeysCheck';
import { useI18n } from '../../../../i18n/useI18n';
import { RecompilerrTestTags } from '../../../../util/RecompilerrTestTags';
import { AppIcon } from '../../../components/AppIcon';

/** The keys of a console do not open its firmware. */
export function FirmwareKeysWarning({ check }: { check: FirmwareKeysCheck }) {
  const { t } = useI18n();
  return (
    <div
      className="info-banner"
      role="alert"
      style={{ padding: '10px 12px' }}
      data-testid={RecompilerrTestTags.MAIN_SETTINGS_FIRMWARE_KEYS_WARNING}
    >
      <div className="od-row od-fill" style={{ alignItems: 'flex-start' }}>
        <AppIcon name="alertTriangle" size="16px" />
        <div className="od-field od-fill" style={{ overflowWrap: 'anywhere' }}>
          <span className="t-title">{t('main_settings_consoles_firmware_keys_mismatch')}</span>
          <span className="t-caption">{t('main_settings_consoles_firmware_keys_mismatch_fix')}</span>
          {check.needed_key ? (
            <span className="t-caption">
              {check.newest_key
                ? t('main_settings_consoles_firmware_keys_mismatch_detail', {
                    needed: check.needed_key,
                    newest: check.newest_key,
                  })
                : t('main_settings_consoles_firmware_keys_mismatch_missing', {
                    needed: check.needed_key,
                  })}
            </span>
          ) : null}
        </div>
      </div>
    </div>
  );
}
