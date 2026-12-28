import { useRef } from 'react';
import type { KeyboardEvent } from 'react';
import type { StorageBackendMode } from '../../../../data/model/StorageBackendMode';
import { useI18n } from '../../../../i18n/useI18n';
import { RecompilerrTestTags } from '../../../../util/RecompilerrTestTags';
import { AppIcon } from '../../../components/AppIcon';
import type { IconName } from '../../../components/IconName';

const MODES: { id: StorageBackendMode; icon: IconName }[] = [
  { id: 'local', icon: 'hardDrive' },
  { id: 'cloud', icon: 'cloud' },
];

/** The checked mode is the active one. Choosing another one only opens its settings. */
export function StorageModeSelectorCard({
  activeMode,
  shownMode,
  cloudReady,
  cloudEncrypted,
  onShowMode,
}: {
  activeMode: StorageBackendMode;
  shownMode: StorageBackendMode;
  cloudReady: boolean;
  /** Whether all that is stored in the cloud gets the ZIP password. */
  cloudEncrypted: boolean;
  onShowMode: (mode: StorageBackendMode) => void;
}) {
  const { t } = useI18n();
  const cardsRef = useRef<(HTMLButtonElement | null)[]>([]);

  const handleKeyDown = (ev: KeyboardEvent, index: number) => {
    const step = { ArrowRight: 1, ArrowDown: 1, ArrowLeft: -1, ArrowUp: -1 }[ev.key];
    if (!step) return;
    ev.preventDefault();
    cardsRef.current[(index + step + MODES.length) % MODES.length]?.focus();
  };

  return (
    <section className="panel-card od-stack" style={{ '--od-gap': '16px' } as React.CSSProperties}>
      <div className="od-field">
        <h2 id="storage-mode-title" className="t-h2">
          {t('main_settings_storage_mode_title')}
        </h2>
        <span className="t-caption">{t('main_settings_storage_mode_desc')}</span>
      </div>

      <div className="storage-mode-grid" role="radiogroup" aria-labelledby="storage-mode-title">
        {MODES.map((mode, index) => {
          const isActive = activeMode === mode.id;
          return (
            <button
              key={mode.id}
              ref={(el) => {
                cardsRef.current[index] = el;
              }}
              type="button"
              role="radio"
              className="storage-mode-card"
              aria-checked={isActive}
              data-shown={shownMode === mode.id}
              tabIndex={shownMode === mode.id ? 0 : -1}
              data-testid={`${RecompilerrTestTags.MAIN_SETTINGS_STORAGE_MODE_PREFIX}${mode.id}`}
              onClick={() => onShowMode(mode.id)}
              onKeyDown={(ev) => handleKeyDown(ev, index)}
            >
              <span className="storage-mode-card__head">
                <AppIcon name={mode.icon} size="20px" />
                <strong className="t-title">
                  {t(`main_settings_storage_mode_${mode.id}_title`)}
                </strong>
                {isActive ? (
                  <span className="status-badge storage-mode-card__badge">
                    <AppIcon name="checkCircle" size="13px" />
                    <span>{t('main_settings_storage_mode_active')}</span>
                  </span>
                ) : mode.id === 'cloud' && !cloudReady ? (
                  <span className="status-badge" data-tone="idle">
                    {t('main_settings_storage_mode_needs_setup')}
                  </span>
                ) : null}
              </span>
              <span className="t-caption">
                {t(
                  mode.id === 'cloud' && !cloudEncrypted
                    ? 'main_settings_storage_mode_cloud_desc_plain'
                    : `main_settings_storage_mode_${mode.id}_desc`,
                )}
              </span>
            </button>
          );
        })}
      </div>
    </section>
  );
}
