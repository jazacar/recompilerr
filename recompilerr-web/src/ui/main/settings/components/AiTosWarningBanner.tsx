import type { AiProviderId } from '../../../../data/model/AiProviderId';
import type { AiTransportMode } from '../../../../data/model/AiTransportMode';
import { useI18n } from '../../../../i18n/useI18n';
import { RecompilerrTestTags } from '../../../../util/RecompilerrTestTags';
import { AppIcon } from '../../../components/AppIcon';

export function AiTosWarningBanner({
  provider,
  transport,
}: {
  provider: AiProviderId;
  transport: AiTransportMode;
}) {
  const { t } = useI18n();
  const showWarning =
    transport === 'cli' ||
    provider === 'claude' ||
    provider === 'openai' ||
    provider === 'antigravity';

  if (!showWarning) {
    return null;
  }

  return (
    <div
      className="ai-tos-warning"
      role="alert"
      data-testid={RecompilerrTestTags.MAIN_SETTINGS_AI_TOS_WARNING}
    >
      <div className="ai-tos-warning__head">
        <AppIcon name="alertTriangle" size="18px" />
        <span className="t-title">{t('main_settings_ai_tos_title')}</span>
      </div>
      <ul className="ai-tos-warning__list">
        <li>{t('main_settings_ai_tos_oauth_ban')}</li>
        <li>{t('main_settings_ai_tos_api_keys')}</li>
        <li>{t('main_settings_ai_tos_shared_server')}</li>
      </ul>
    </div>
  );
}
