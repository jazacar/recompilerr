import { WEBDAV_TEST_STEPS } from '../../../../data/model/WebdavTestStep';
import { useI18n } from '../../../../i18n/useI18n';
import { RecompilerrTestTags } from '../../../../util/RecompilerrTestTags';
import { AppIcon } from '../../../components/AppIcon';

/** The steps of a connection test that failed: the server stops at the first one that does not work. */
export function WebdavTestSteps({ failedStep }: { failedStep: string }) {
  const { t } = useI18n();
  const failedIndex = WEBDAV_TEST_STEPS.findIndex((step) => step === failedStep);
  if (failedIndex < 0) return null;

  return (
    <div className="od-field" style={{ '--od-gap': '8px' } as React.CSSProperties}>
      <h3 id="webdav-steps-title" className="t-title">
        {t('main_settings_webdav_steps_title')}
      </h3>
      <ol
        className="webdav-steps"
        aria-labelledby="webdav-steps-title"
        data-testid={RecompilerrTestTags.MAIN_SETTINGS_WEBDAV_STEPS}
      >
        {WEBDAV_TEST_STEPS.map((step, index) => {
          const state = index < failedIndex ? 'done' : index === failedIndex ? 'failed' : 'pending';
          return (
            <li key={step} data-state={state}>
              <AppIcon
                name={state === 'done' ? 'checkCircle' : state === 'failed' ? 'alertCircle' : 'circleDashed'}
                size="16px"
              />
              <span className="od-fill">{t(`main_settings_webdav_step_${step}`)}</span>
              <span className="t-caption">
                {t(
                  state === 'done'
                    ? 'main_settings_storage_step_done'
                    : state === 'failed'
                      ? 'main_settings_webdav_step_failed'
                      : 'main_settings_webdav_step_not_done',
                )}
              </span>
            </li>
          );
        })}
      </ol>
    </div>
  );
}
