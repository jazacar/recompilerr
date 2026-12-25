import { useState } from 'react';
import type { AppSettings } from '../../../../data/model/AppSettings';
import { useI18n } from '../../../../i18n/useI18n';
import { RecompilerrTestTags } from '../../../../util/RecompilerrTestTags';
import { AppButton } from '../../../components/AppButton';
import { AppIcon } from '../../../components/AppIcon';
import { ConfirmDialog } from '../../../components/ConfirmDialog';

export function ApiAccessPolicyCard({
  settings,
  currentUsername,
  isSaving,
  onSetAuthRequired,
}: {
  settings: AppSettings;
  currentUsername: string;
  isSaving: boolean;
  onSetAuthRequired: (required: boolean) => Promise<boolean>;
}) {
  const { t } = useI18n();
  const [confirmDisableOpen, setConfirmDisableOpen] = useState(false);

  const authRequired = settings.api_auth_required !== false;
  const forcedByEnv = Boolean(settings.api_auth_forced_by_env);
  const boundUsername = settings.api_unauthenticated_admin_username || currentUsername;

  const handleToggleChange = (nextRequired: boolean) => {
    if (forcedByEnv) return;
    if (!nextRequired) {
      setConfirmDisableOpen(true);
      return;
    }
    void onSetAuthRequired(true);
  };

  return (
    <section
      className="panel-card od-stack"
      style={{ '--od-gap': '14px' } as React.CSSProperties}
      data-testid={RecompilerrTestTags.MAIN_SETTINGS_API_POLICY_CARD}
    >
      <div className="od-row" style={{ justifyContent: 'space-between', flexWrap: 'wrap', gap: '12px' }}>
        <div className="od-row" style={{ '--od-gap': '10px' } as React.CSSProperties}>
          <AppIcon name="shield" size="20px" />
          <div className="od-field">
            <h2 className="t-h2">{t('main_settings_api_policy_title')}</h2>
            <p className="t-caption">{t('main_settings_api_policy_desc')}</p>
          </div>
        </div>
        <label className="rec-switch">
          <input
            type="checkbox"
            checked={authRequired}
            disabled={forcedByEnv || isSaving}
            aria-label={t('main_settings_api_policy_toggle_label')}
            data-testid={RecompilerrTestTags.MAIN_SETTINGS_API_AUTH_TOGGLE}
            onChange={(ev) => handleToggleChange(ev.target.checked)}
          />
        </label>
      </div>

      {forcedByEnv ? (
        <div
          className="info-banner info-banner--info"
          role="status"
          data-testid={RecompilerrTestTags.MAIN_SETTINGS_API_AUTH_LOCKED}
        >
          <div className="od-row" style={{ '--od-gap': '10px' } as React.CSSProperties}>
            <AppIcon name="lock" size="16px" />
            <span className="t-caption">{t('main_settings_api_policy_forced_env')}</span>
          </div>
        </div>
      ) : !authRequired ? (
        <div
          className="info-banner info-banner--warning"
          role="alert"
          data-testid={RecompilerrTestTags.MAIN_SETTINGS_API_AUTH_WARNING}
        >
          <div
            className="od-row"
            style={{ justifyContent: 'space-between', flexWrap: 'wrap', gap: '12px' }}
          >
            <div className="od-row od-fill" style={{ '--od-gap': '10px' } as React.CSSProperties}>
              <AppIcon name="alertTriangle" size="18px" />
              <span className="t-caption">
                {t('main_settings_api_policy_warning', { username: boundUsername })}
              </span>
            </div>
            <AppButton
              variant="secondary"
              size="sm"
              loading={isSaving}
              data-testid={RecompilerrTestTags.MAIN_SETTINGS_API_REENABLE_BTN}
              onClick={() => void onSetAuthRequired(true)}
            >
              <span>{t('main_settings_api_policy_reenable')}</span>
            </AppButton>
          </div>
        </div>
      ) : null}

      <ConfirmDialog
        open={confirmDisableOpen}
        title={t('main_settings_api_policy_confirm_title')}
        message={t('main_settings_api_policy_confirm_message', { username: currentUsername })}
        confirmLabel={t('main_settings_api_policy_confirm_accept')}
        loading={isSaving}
        onCancel={() => setConfirmDisableOpen(false)}
        onConfirm={() => {
          void onSetAuthRequired(false).then((ok) => {
            if (ok) setConfirmDisableOpen(false);
          });
        }}
      />
    </section>
  );
}
