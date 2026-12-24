import { useI18n } from '../../../../i18n/useI18n';

export function SetupStepIndicator({ step }: { step: 1 | 2 }) {
  const { t } = useI18n();

  return (
    <div className="setup-steps">
      <div className="setup-step-pill" data-active={step === 1}>
        {t('auth_setup_step_1')}
      </div>
      <div className="setup-step-pill" data-active={step === 2}>
        {t('auth_setup_step_2')}
      </div>
    </div>
  );
}
