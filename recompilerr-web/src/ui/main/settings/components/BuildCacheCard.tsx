import { useRef, useState } from 'react';
import type { KeyboardEvent } from 'react';
import type { BuildCacheMode } from '../../../../data/model/BuildCacheMode';
import { useI18n } from '../../../../i18n/useI18n';
import { FormatHelper } from '../../../../util/FormatHelper';
import { RecompilerrTestTags } from '../../../../util/RecompilerrTestTags';
import { AppIcon } from '../../../components/AppIcon';
import { ConfirmDialog } from '../../../components/ConfirmDialog';
import type { IconName } from '../../../components/IconName';

const MODES: { id: BuildCacheMode; icon: IconName }[] = [
  { id: 'automatic', icon: 'sparkles' },
  { id: 'minimal', icon: 'minimize' },
];

export function BuildCacheCard({
  mode,
  cacheBytes,
  isSaving,
  onChangeMode,
}: {
  mode: BuildCacheMode;
  /** Missing while the server measures the caches. */
  cacheBytes?: number | null;
  isSaving: boolean;
  /** Gives whether it was saved. */
  onChangeMode: (mode: BuildCacheMode) => Promise<boolean>;
}) {
  const { t } = useI18n();
  const cardsRef = useRef<(HTMLButtonElement | null)[]>([]);
  const [isConfirming, setIsConfirming] = useState(false);

  const handleKeyDown = (ev: KeyboardEvent, index: number) => {
    const step = { ArrowRight: 1, ArrowDown: 1, ArrowLeft: -1, ArrowUp: -1 }[ev.key];
    if (!step) return;
    ev.preventDefault();
    cardsRef.current[(index + step + MODES.length) % MODES.length]?.focus();
  };

  const handleChoose = (chosen: BuildCacheMode) => {
    if (isSaving || chosen === mode) return;
    if (chosen === 'minimal') setIsConfirming(true);
    else void onChangeMode(chosen);
  };

  const handleConfirm = async () => {
    if (await onChangeMode('minimal')) setIsConfirming(false);
  };

  const size = cacheBytes == null ? null : FormatHelper.formatBytes(cacheBytes);
  const deletedNow =
    size === null
      ? t('main_settings_build_cache_confirm_unknown')
      : cacheBytes === 0
        ? t('main_settings_build_cache_confirm_none')
        : t('main_settings_build_cache_confirm_size', { size });

  return (
    <section
      className="panel-card od-stack"
      style={{ '--od-gap': '16px' } as React.CSSProperties}
      aria-busy={isSaving}
      data-testid={RecompilerrTestTags.MAIN_SETTINGS_BUILD_CACHE_CARD}
    >
      <div className="od-field">
        <h2 id="build-cache-title" className="t-h2">
          {t('main_settings_build_cache_title')}
        </h2>
        <span className="t-caption">{t('main_settings_build_cache_desc')}</span>
      </div>

      <div className="storage-mode-grid" role="radiogroup" aria-labelledby="build-cache-title">
        {MODES.map(({ id, icon }, index) => (
          <button
            key={id}
            ref={(el) => {
              cardsRef.current[index] = el;
            }}
            type="button"
            role="radio"
            className="storage-mode-card"
            aria-checked={mode === id}
            aria-disabled={isSaving}
            tabIndex={mode === id ? 0 : -1}
            data-testid={`${RecompilerrTestTags.MAIN_SETTINGS_BUILD_CACHE_MODE_PREFIX}${id}`}
            onClick={() => handleChoose(id)}
            onKeyDown={(ev) => handleKeyDown(ev, index)}
          >
            <span className="storage-mode-card__head">
              <AppIcon name={icon} size="20px" />
              <strong className="t-title">{t(`main_settings_build_cache_${id}_title`)}</strong>
              {mode === id ? (
                <span className="status-badge storage-mode-card__badge">
                  <AppIcon name="checkCircle" size="13px" />
                  <span>{t('main_settings_storage_mode_active')}</span>
                </span>
              ) : null}
            </span>
            <span className="t-caption">{t(`main_settings_build_cache_${id}_desc`)}</span>
          </button>
        ))}
      </div>

      <div
        className="od-row"
        style={{ justifyContent: 'space-between' }}
        data-testid={RecompilerrTestTags.MAIN_SETTINGS_BUILD_CACHE_SIZE}
      >
        <span className="t-caption">{t('main_settings_build_cache_size')}</span>
        <span className="t-mono">{size ?? t('main_settings_build_cache_calculating')}</span>
      </div>

      <ConfirmDialog
        open={isConfirming}
        title={t('main_settings_build_cache_confirm_title')}
        message={`${deletedNow} ${t('main_settings_build_cache_confirm_desc')}`}
        confirmLabel={t('main_settings_build_cache_confirm_btn')}
        loading={isSaving}
        onCancel={() => setIsConfirming(false)}
        onConfirm={() => void handleConfirm()}
      />
    </section>
  );
}
