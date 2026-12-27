import { useMemo, useRef, useState } from 'react';
import type { AiProviderId } from '../../../../data/model/AiProviderId';
import type { AiProviderInfo } from '../../../../data/model/AiProviderInfo';
import type { AiTransportMode } from '../../../../data/model/AiTransportMode';
import type { AiUsageResponse } from '../../../../data/model/AiUsageResponse';
import type { TestOpenCodeResult } from '../../../../data/model/TestOpenCodeResult';
import type { UserAiSettingsResponse } from '../../../../data/model/UserAiSettingsResponse';
import { useI18n } from '../../../../i18n/useI18n';
import { RecompilerrTestTags } from '../../../../util/RecompilerrTestTags';
import { AppButton } from '../../../components/AppButton';
import { AppIcon } from '../../../components/AppIcon';
import { LoadingRegion } from '../../../components/LoadingRegion';
import { SkeletonBlock } from '../../../components/SkeletonBlock';
import { AiTosWarningBanner } from './AiTosWarningBanner';
import { AiUsageCard } from './AiUsageCard';

const CUSTOM_OPTION_VALUE = '__custom__';
const DEFAULT_MODEL = 'opencode/big-pickle';

const FALLBACK_PROVIDERS: AiProviderInfo[] = [
  {
    id: 'opencode',
    name: 'OpenCode',
    supported_transports: ['cli', 'api'],
    default_transport: 'cli',
    default_model: 'opencode/big-pickle',
    cli_binary: 'opencode',
    cli_detected: false,
    requires_api_key_in_api_mode: true,
    supports_usage_quota: true,
    has_subscription_tos_warning: false,
  },
  {
    id: 'claude',
    name: 'Claude (Anthropic)',
    supported_transports: ['cli', 'api'],
    default_transport: 'api',
    default_model: 'claude-sonnet-4-5',
    cli_binary: 'claude',
    cli_detected: false,
    requires_api_key_in_api_mode: true,
    supports_usage_quota: false,
    has_subscription_tos_warning: true,
  },
  {
    id: 'openai',
    name: 'OpenAI (Codex / API)',
    supported_transports: ['cli', 'api'],
    default_transport: 'api',
    default_model: 'gpt-5.2-codex',
    cli_binary: 'codex',
    cli_detected: false,
    requires_api_key_in_api_mode: true,
    supports_usage_quota: false,
    has_subscription_tos_warning: true,
  },
  {
    id: 'antigravity',
    name: 'Antigravity (Google / Gemini)',
    supported_transports: ['cli', 'api'],
    default_transport: 'api',
    default_model: 'gemini-2.5-pro',
    cli_binary: 'agy',
    cli_detected: false,
    requires_api_key_in_api_mode: true,
    supports_usage_quota: false,
    has_subscription_tos_warning: true,
  },
  {
    id: 'openrouter',
    name: 'OpenRouter',
    supported_transports: ['cli', 'api'],
    default_transport: 'api',
    default_model: 'anthropic/claude-sonnet-4.5',
    cli_binary: 'opencode',
    cli_detected: false,
    requires_api_key_in_api_mode: true,
    supports_usage_quota: true,
    has_subscription_tos_warning: false,
  },
];

const KEY_PLACEHOLDERS: Record<AiProviderId, string> = {
  opencode: 'oc_live_...',
  claude: 'sk-ant-api03-...',
  openai: 'sk-proj-...',
  antigravity: 'AIza...',
  openrouter: 'sk-or-v1-...',
};

export function UserAiSettingsTab({
  userAiSettings,
  aiProviders,
  models,
  modelsSource,
  modelsLoading,
  modelsFailed,
  usage,
  usageLoading,
  usageFailed,
  isSavingToken,
  isSavingModel,
  isClearing,
  testLoading,
  testResult,
  isAdminSection,
  onSelectProvider,
  onSelectTransport,
  onSaveToken,
  onSelectModel,
  onSaveCustomModel,
  onClearSettings,
  onRefreshModels,
  onRefreshUsage,
  onTestConnection,
}: {
  userAiSettings: UserAiSettingsResponse | null;
  aiProviders: AiProviderInfo[];
  models: string[];
  modelsSource: string | null;
  modelsLoading: boolean;
  modelsFailed: boolean;
  usage: AiUsageResponse | null;
  usageLoading: boolean;
  usageFailed: boolean;
  isSavingToken: boolean;
  isSavingModel: boolean;
  isClearing: boolean;
  testLoading: boolean;
  testResult: TestOpenCodeResult | null;
  isAdminSection?: boolean;
  onSelectProvider: (provider: AiProviderId) => void;
  onSelectTransport: (transport: AiTransportMode) => void;
  onSaveToken: (token: string) => Promise<boolean>;
  onSelectModel: (model: string) => void;
  onSaveCustomModel: (model: string) => Promise<boolean>;
  onClearSettings: () => Promise<boolean>;
  onRefreshModels: () => void;
  onRefreshUsage: () => void;
  onTestConnection: (token?: string, model?: string) => void;
}) {
  const { t } = useI18n();
  const [tokenInput, setTokenInput] = useState('');
  const [revealToken, setRevealToken] = useState(false);
  const [customMode, setCustomMode] = useState(false);
  const [customModelInput, setCustomModelInput] = useState('');
  const customModelRef = useRef(customModelInput);
  customModelRef.current = customModelInput;

  const providers = aiProviders.length > 0 ? aiProviders : FALLBACK_PROVIDERS;
  const ai = userAiSettings?.ai ?? null;
  const activeProvider: AiProviderId = ai?.provider ?? 'opencode';
  const activeTransport: AiTransportMode = ai?.transport ?? 'cli';
  const activeProviderInfo =
    providers.find((p) => p.id === activeProvider) ?? providers[0];
  const activeModel = ai?.model?.trim() || activeProviderInfo.default_model || DEFAULT_MODEL;
  const isConfigured = Boolean(userAiSettings?.configured);
  const hasKeySet = Boolean(ai?.api_key_set);
  const keyMasked = ai?.api_key_masked ?? '';
  const isProhibitedOauthPaste = tokenInput.trim().toLowerCase().startsWith('sk-ant-oat');

  const modelList = useMemo(() => {
    const base = models.length > 0 ? [...models] : [activeModel];
    if (activeModel && !base.includes(activeModel)) {
      base.unshift(activeModel);
    }
    return base;
  }, [models, activeModel]);

  if (!userAiSettings || userAiSettings.mode === 'global') {
    return (
      <section
        className="panel-card od-stack"
        style={{ '--od-gap': '14px' } as React.CSSProperties}
        data-testid={RecompilerrTestTags.MAIN_SETTINGS_AI_USER_GLOBAL_NOTICE}
      >
        <div className="od-row" style={{ '--od-gap': '10px' } as React.CSSProperties}>
          <AppIcon name="shield" size="22px" />
          <div className="od-field">
            <h2 className="t-h2">{t('main_settings_ai_user_global_title')}</h2>
            <p className="t-caption">{t('main_settings_ai_user_global_desc')}</p>
          </div>
        </div>
        <div className="info-banner" role="status">
          <span className="t-caption">{t('main_settings_ai_user_global_hint')}</span>
        </div>
      </section>
    );
  }

  const handleSaveToken = async () => {
    if (isProhibitedOauthPaste) return;
    if (await onSaveToken(tokenInput.trim())) {
      setTokenInput('');
    }
  };

  const handleSaveCustomModel = async () => {
    const trimmed = customModelInput.trim();
    if (!trimmed) return;
    if (await onSaveCustomModel(trimmed)) {
      if (customModelRef.current === customModelInput) setCustomMode(false);
    }
  };

  return (
    <div
      className="od-stack"
      style={{ '--od-gap': '18px' } as React.CSSProperties}
      data-testid={RecompilerrTestTags.MAIN_SETTINGS_AI_USER_CARD}
    >
      <section className="panel-card od-stack" style={{ '--od-gap': '16px' } as React.CSSProperties}>
        <div className="od-row" style={{ justifyContent: 'space-between', flexWrap: 'wrap', gap: '8px' }}>
          <div className="od-row" style={{ '--od-gap': '10px' } as React.CSSProperties}>
            <AppIcon name="opencode" size="22px" />
            <div className="od-field">
              <h2 className="t-h2">
                {isAdminSection
                  ? t('main_settings_ai_user_admin_personal_title')
                  : t('main_settings_ai_user_title')}
              </h2>
              <p className="t-caption">{t('main_settings_ai_user_desc')}</p>
            </div>
          </div>
          <div className="od-cluster">
            <span className="status-badge" data-tone={isConfigured ? 'ready' : 'idle'}>
              {isConfigured
                ? t('main_settings_ai_connected')
                : t('main_settings_ai_disconnected')}
            </span>
            {isConfigured || hasKeySet ? (
              <AppButton
                variant="danger"
                size="sm"
                icon="trash"
                iconSize="14px"
                loading={isClearing}
                data-testid={RecompilerrTestTags.MAIN_SETTINGS_AI_USER_CLEAR_BTN}
                onClick={() => void onClearSettings()}
              >
                <span>{t('main_settings_ai_user_clear_btn')}</span>
              </AppButton>
            ) : null}
          </div>
        </div>

        <div className="info-banner info-banner--warning" role="status">
          <div className="od-row" style={{ '--od-gap': '10px', alignItems: 'flex-start' } as React.CSSProperties}>
            <AppIcon name="alertTriangle" size="18px" />
            <span className="t-caption">{t('main_settings_ai_user_dedicated_key_warning')}</span>
          </div>
        </div>

        <div className="ai-provider-grid" role="radiogroup" aria-label={t('main_settings_ai_provider_title')}>
          {providers.map((prov) => {
            const isSelected = prov.id === activeProvider;
            const hasSavedKey = Boolean(ai?.provider_keys_set?.[prov.id]);
            return (
              <button
                key={prov.id}
                type="button"
                role="radio"
                aria-checked={isSelected}
                className={`ai-provider-card ${isSelected ? 'ai-provider-card--active' : ''}`}
                data-testid={`${RecompilerrTestTags.MAIN_SETTINGS_AI_PROVIDER_PREFIX}user_${prov.id}`}
                onClick={() => {
                  setTokenInput('');
                  setCustomMode(false);
                  onSelectProvider(prov.id);
                }}
              >
                <div className="ai-provider-card__head">
                  <span className="t-title">{prov.name}</span>
                  {hasSavedKey ? (
                    <span className="status-badge" data-tone="ready">
                      {t('main_settings_ai_key_saved')}
                    </span>
                  ) : null}
                </div>
                <span className="t-caption">{prov.default_model}</span>
              </button>
            );
          })}
        </div>

        <div className="ai-transport-grid" role="radiogroup" aria-label={t('main_settings_ai_transport_title')}>
          <button
            type="button"
            role="radio"
            aria-checked={activeTransport === 'cli'}
            className={`ai-transport-card ${activeTransport === 'cli' ? 'ai-transport-card--active' : ''}`}
            data-testid={`${RecompilerrTestTags.MAIN_SETTINGS_AI_TRANSPORT_PREFIX}user_cli`}
            onClick={() => onSelectTransport('cli')}
          >
            <span className="t-title">{t('main_settings_ai_transport_cli_title')}</span>
            <span className="t-caption">{t('main_settings_ai_transport_cli_desc')}</span>
          </button>
          <button
            type="button"
            role="radio"
            aria-checked={activeTransport === 'api'}
            className={`ai-transport-card ${activeTransport === 'api' ? 'ai-transport-card--active' : ''}`}
            data-testid={`${RecompilerrTestTags.MAIN_SETTINGS_AI_TRANSPORT_PREFIX}user_api`}
            onClick={() => onSelectTransport('api')}
          >
            <span className="t-title">{t('main_settings_ai_transport_api_title')}</span>
            <span className="t-caption">{t('main_settings_ai_transport_api_desc')}</span>
          </button>
        </div>

        {activeProviderInfo.has_subscription_tos_warning ? (
          <AiTosWarningBanner
            provider={activeProvider}
            transport={activeTransport}
          />
        ) : null}

        <div className="form-field">
          <label className="form-label" htmlFor="user-ai-api-key-input">
            {t('main_settings_ai_key_label', { provider: activeProviderInfo.name })}
          </label>
          <div className="od-row" style={{ '--od-gap': '8px', flexWrap: 'wrap' } as React.CSSProperties}>
            <div className="form-input-wrap od-fill">
              <input
                id="user-ai-api-key-input"
                className="form-input t-mono"
                type={revealToken ? 'text' : 'password'}
                placeholder={hasKeySet ? keyMasked : KEY_PLACEHOLDERS[activeProvider]}
                value={tokenInput}
                data-testid={`${RecompilerrTestTags.MAIN_SETTINGS_AI_TOKEN_INPUT}_user`}
                onChange={(ev) => setTokenInput(ev.target.value)}
              />
              <button
                type="button"
                className="form-input-action"
                aria-label={t('common_show_password')}
                onClick={() => setRevealToken((prev) => !prev)}
              >
                <AppIcon name={revealToken ? 'eyeOff' : 'eye'} size="16px" />
              </button>
            </div>
            <AppButton
              variant="primary"
              loading={isSavingToken}
              disabled={!tokenInput.trim() || isProhibitedOauthPaste}
              data-testid={`${RecompilerrTestTags.MAIN_SETTINGS_AI_TOKEN_SAVE}_user`}
              onClick={() => void handleSaveToken()}
            >
              <span>{t('common_save')}</span>
            </AppButton>
          </div>
          {isProhibitedOauthPaste ? (
            <div
              className="info-banner info-banner--error"
              role="alert"
              data-testid={RecompilerrTestTags.MAIN_SETTINGS_USER_AI_OAUTH_BLOCKED_ERROR}
            >
              <div
                className="od-row"
                style={{ '--od-gap': '8px', alignItems: 'flex-start' } as React.CSSProperties}
              >
                <AppIcon name="alertTriangle" size="16px" />
                <span className="t-caption" style={{ color: 'var(--status-error-text)' }}>
                  {t('common_error_ai_consumer_oauth_token_prohibited')}
                </span>
              </div>
            </div>
          ) : null}
        </div>

        <div className="form-field">
          <div className="od-row" style={{ justifyContent: 'space-between', flexWrap: 'wrap', gap: '8px' }}>
            <label className="form-label" htmlFor="user-ai-model-select">
              {t('main_settings_ai_provider_model_label', {
                provider: activeProviderInfo?.name ?? 'AI',
              })}
              {modelsSource ? (
                <span className="t-mono" style={{ marginLeft: '8px', fontSize: '0.72rem', color: 'var(--text-muted)' }}>
                  ({modelsSource})
                </span>
              ) : null}
            </label>
            <AppButton
              variant="ghost"
              size="sm"
              icon="refresh"
              iconSize="13px"
              loading={modelsLoading}
              onClick={onRefreshModels}
            >
              <span>{t('main_settings_ai_model_refresh')}</span>
            </AppButton>
          </div>
          {modelsLoading ? (
            <LoadingRegion label={t('main_settings_ai_model_loading')}>
              <SkeletonBlock width="100%" height="38px" />
            </LoadingRegion>
          ) : modelsFailed ? (
            <span className="t-caption">{t('main_settings_ai_model_error')}</span>
          ) : (
            <select
              id="user-ai-model-select"
              className="form-select t-mono"
              value={customMode ? CUSTOM_OPTION_VALUE : activeModel}
              data-testid={`${RecompilerrTestTags.MAIN_SETTINGS_AI_MODEL_SELECT}_user`}
              onChange={(ev) => {
                if (ev.target.value === CUSTOM_OPTION_VALUE) {
                  setCustomMode(true);
                  setCustomModelInput(activeModel);
                } else {
                  setCustomMode(false);
                  onSelectModel(ev.target.value);
                }
              }}
            >
              {modelList.map((m) => (
                <option key={m} value={m}>
                  {m}
                </option>
              ))}
              <option value={CUSTOM_OPTION_VALUE}>{t('main_settings_ai_model_custom_option')}</option>
            </select>
          )}
          {customMode ? (
            <div className="od-row" style={{ '--od-gap': '8px', marginTop: '8px' } as React.CSSProperties}>
              <input
                className="form-input t-mono od-fill"
                type="text"
                value={customModelInput}
                placeholder={activeProviderInfo.default_model}
                onChange={(ev) => setCustomModelInput(ev.target.value)}
              />
              <AppButton
                variant="secondary"
                loading={isSavingModel}
                disabled={!customModelInput.trim()}
                onClick={() => void handleSaveCustomModel()}
              >
                <span>{t('common_save')}</span>
              </AppButton>
            </div>
          ) : null}
        </div>

        <div className="od-row" style={{ '--od-gap': '12px', flexWrap: 'wrap' } as React.CSSProperties}>
          <AppButton
            variant="secondary"
            icon="check"
            iconSize="15px"
            loading={testLoading}
            disabled={isProhibitedOauthPaste}
            data-testid={`${RecompilerrTestTags.MAIN_SETTINGS_AI_TEST_BTN}_user`}
            onClick={() => onTestConnection(tokenInput.trim() || undefined, activeModel)}
          >
            <span>{t('main_settings_ai_test_btn')}</span>
          </AppButton>
          {testResult ? (
            <span className="status-badge" data-tone={testResult.ok ? 'ready' : 'error'}>
              {testResult.message}
            </span>
          ) : null}
        </div>
      </section>

      <AiUsageCard
        usage={usage}
        provider={activeProvider}
        loading={usageLoading}
        failed={usageFailed}
        onRefresh={onRefreshUsage}
      />
    </div>
  );
}
