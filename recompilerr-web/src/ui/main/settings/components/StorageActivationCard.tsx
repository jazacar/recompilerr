import type { StorageBackendMode } from '../../../../data/model/StorageBackendMode';
import { useI18n } from '../../../../i18n/useI18n';
import { RecompilerrTestTags } from '../../../../util/RecompilerrTestTags';
import { AppButton } from '../../../components/AppButton';
import { AppIcon } from '../../../components/AppIcon';

/** Activates the mode whose settings are open, once its steps are done. */
export function StorageActivationCard({
  mode,
  steps,
  loading,
  error,
  onActivate,
}: {
  mode: StorageBackendMode;
  steps: { labelKey: string; done: boolean }[];
  loading: boolean;
  error: string | null;
  onActivate: () => void;
}) {
  const { t } = useI18n();

  return (
    <section
      className="panel-card od-stack"
      style={{ '--od-gap': '16px' } as React.CSSProperties}
      data-testid={RecompilerrTestTags.MAIN_SETTINGS_STORAGE_ACTIVATION}
    >
      <div className="od-field" role="status">
        <h2 className="t-h2">{t(`main_settings_storage_activate_${mode}_title`)}</h2>
        <span className="t-caption">{t(`main_settings_storage_activate_${mode}_desc`)}</span>
      </div>

      {steps.length > 0 ? (
        <ol className="storage-steps">
          {steps.map((step, index) => (
            <li key={step.labelKey} data-done={step.done}>
              <AppIcon name={step.done ? 'checkCircle' : 'circleDashed'} size="18px" />
              <span className="od-fill">{`${index + 1}. ${t(step.labelKey)}`}</span>
              <span className="t-caption">
                {t(
                  step.done
                    ? 'main_settings_storage_step_done'
                    : 'main_settings_storage_step_pending',
                )}
              </span>
            </li>
          ))}
        </ol>
      ) : null}

      {error ? (
        <div className="info-banner info-banner--error" role="alert">
          <span className="t-caption" style={{ color: 'var(--status-error-text)' }}>
            {error}
          </span>
        </div>
      ) : null}

      <div>
        <AppButton
          variant="primary"
          icon="check"
          className="storage-activate-btn"
          loading={loading}
          disabled={steps.some((step) => !step.done)}
          data-testid={RecompilerrTestTags.MAIN_SETTINGS_STORAGE_ACTIVATE_BTN}
          onClick={onActivate}
        >
          <span>{t(`main_settings_storage_activate_${mode}_btn`)}</span>
        </AppButton>
      </div>
    </section>
  );
}
