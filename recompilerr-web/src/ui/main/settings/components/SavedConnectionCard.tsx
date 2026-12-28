import { useI18n } from '../../../../i18n/useI18n';
import { RecompilerrTestTags } from '../../../../util/RecompilerrTestTags';
import { AppButton } from '../../../components/AppButton';

/** For a provider that is connected while the server uses another one. */
export function SavedConnectionCard({
  providerName,
  isSaving,
  onUse,
}: {
  providerName: string;
  isSaving: boolean;
  onUse: () => void;
}) {
  const { t } = useI18n();

  return (
    <section className="panel-card od-stack" style={{ '--od-gap': '16px' } as React.CSSProperties}>
      <div className="od-field">
        <h2 className="t-h2">{t('main_settings_cloud_use_title', { provider: providerName })}</h2>
        <span className="t-caption">{t('main_settings_cloud_use_desc')}</span>
      </div>
      <div>
        <AppButton
          variant="primary"
          icon="check"
          iconSize="15px"
          loading={isSaving}
          data-testid={RecompilerrTestTags.MAIN_SETTINGS_CLOUD_USE_BTN}
          onClick={onUse}
        >
          <span>{t('main_settings_cloud_use_btn', { provider: providerName })}</span>
        </AppButton>
      </div>
    </section>
  );
}
