import { useMemo, useRef, useState } from 'react';
import type { AiProviderId } from '../../../../data/model/AiProviderId';
import type { AiProviderInfo } from '../../../../data/model/AiProviderInfo';
import type { AiTransportMode } from '../../../../data/model/AiTransportMode';
import type { AiUsageResponse } from '../../../../data/model/AiUsageResponse';
import type { AppSettings } from '../../../../data/model/AppSettings';
import type { OpenCodeUsageResponse } from '../../../../data/model/OpenCodeUsageResponse';
import type { TestOpenCodeResult } from '../../../../data/model/TestOpenCodeResult';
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
const FALLBACK_AUTO = 'auto';
const FALLBACK_NONE = 'none';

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

const CLI_SETUP_HINT_KEYS: Record<AiProviderId, string> = {
  opencode: 'main_settings_ai_cli_hint_opencode',
  claude: 'main_settings_ai_cli_hint_claude',
  openai: 'main_settings_ai_cli_hint_openai',
  antigravity: 'main_settings_ai_cli_hint_antigravity',
  openrouter: 'main_settings_ai_cli_hint_openrouter',
};

const API_CONSOLE_HINT_KEYS: Record<AiProviderId, string> = {
  opencode: 'main_settings_ai_opencode_token_hint',
  claude: 'main_settings_ai_api_hint_claude',
  openai: 'main_settings_ai_api_hint_openai',
  antigravity: 'main_settings_ai_api_hint_antigravity',
  openrouter: 'main_settings_ai_api_hint_openrouter',
};

export function AiSettingsTab({
  settings,
  aiProviders,
  opencodeModels,
  opencodeModelsSource,
  opencodeModelsLoading,
  opencodeModelsFailed,
  opencodeUsage,
  opencodeUsageLoading,
  opencodeUsageFailed,
  isSavingOpenCodeToken,
  isSavingModel,
  isSavingFallbackModel,
  isSavingGithubToken,
  aiTestLoading,
  aiTestResult,
  onSelectProvider,
  onSelectTransport,
  onSaveOpenCodeToken,
  onSelectOpenCodeModel,
  onSaveCustomModel,
  onSelectFallbackModel,
  onSaveCustomFallbackModel,
  onRefreshModels,
  onRefreshUsage,
  onTestOpenCode,
  onSaveGithubToken,
}: {
  settings: AppSettings;
  aiProviders: AiProviderInfo[];
  opencodeModels: string[];
  opencodeModelsSource: string | null;
  opencodeModelsLoading: boolean;
  opencodeModelsFailed: boolean;
  opencodeUsage: AiUsageResponse | OpenCodeUsageResponse | null;
  opencodeUsageLoading: boolean;
  opencodeUsageFailed: boolean;
  isSavingOpenCodeToken: boolean;
  isSavingModel: boolean;
  isSavingFallbackModel: boolean;
  isSavingGithubToken: boolean;
  aiTestLoading: boolean;
  aiTestResult: TestOpenCodeResult | null;
  onSelectProvider: (provider: AiProviderId) => void;
  onSelectTransport: (transport: AiTransportMode) => void;
  onSaveOpenCodeToken: (token: string) => Promise<boolean>;
  onSelectOpenCodeModel: (model: string) => void;
  onSaveCustomModel: (model: string) => Promise<boolean>;
  onSelectFallbackModel: (model: string) => void;
  onSaveCustomFallbackModel: (model: string) => Promise<boolean>;
  onRefreshModels: () => void;
  onRefreshUsage: () => void;
  onTestOpenCode: (token?: string, model?: string) => void;
  onSaveGithubToken: (token: string) => Promise<boolean>;
}) {
  const { t } = useI18n();
  const [tokenInput, setTokenInput] = useState('');
  const [githubInput, setGithubInput] = useState('');
  const [revealToken, setRevealToken] = useState(false);
  const [revealGithub, setRevealGithub] = useState(false);
  const [customMode, setCustomMode] = useState(false);
  const [customModelInput, setCustomModelInput] = useState('');
  const customModelRef = useRef(customModelInput);
  customModelRef.current = customModelInput;
  const [customFallbackMode, setCustomFallbackMode] = useState(false);
  const [customFallbackInput, setCustomFallbackInput] = useState('');
  const customFallbackRef = useRef(customFallbackInput);
  customFallbackRef.current = customFallbackInput;

  const providers = aiProviders.length > 0 ? aiProviders : FALLBACK_PROVIDERS;
  const activeProvider: AiProviderId = settings.ai?.provider ?? 'opencode';
  const activeTransport: AiTransportMode = settings.ai?.transport ?? 'cli';
  const activeProviderInfo =
    providers.find((p) => p.id === activeProvider) ?? providers[0];

  const activeModel =
    settings.ai?.model?.trim() ||
    (activeProvider === 'opencode' ? settings.opencode_model?.trim() : '') ||
    activeProviderInfo.default_model ||
    DEFAULT_MODEL;
  const rawFallback = settings.opencode_fallback_model?.trim() || FALLBACK_AUTO;
  const activeFallback =
    rawFallback.toLowerCase() === FALLBACK_AUTO
      ? FALLBACK_AUTO
      : rawFallback.toLowerCase() === FALLBACK_NONE
        ? FALLBACK_NONE
        : rawFallback;
  const showOpenCodeFallback = activeProvider === 'opencode' && activeTransport === 'cli';
  const isConnected =
    activeProvider === 'opencode'
      ? Boolean(settings.ai?.connected ?? settings.opencode_connected)
      : Boolean(settings.ai?.connected);
  const isKeySet =
    activeProvider === 'opencode'
      ? Boolean(settings.ai?.api_key_set ?? settings.opencode_token_set)
      : Boolean(settings.ai?.api_key_set);
  const maskedKey =
    (activeProvider === 'opencode'
      ? settings.ai?.api_key_masked || settings.opencode_token_masked
      : settings.ai?.api_key_masked) || KEY_PLACEHOLDERS[activeProvider];

  // Immediate client-side rejection of prohibited Anthropic consumer OAuth tokens
  const isProhibitedOauthToken = tokenInput.trim().toLowerCase().startsWith('sk-ant-oat');

  const groupedModels = useMemo(() => {
    const unique = Array.from(new Set(opencodeModels.length > 0 ? opencodeModels : [activeModel]));
    const zen: string[] = [];
    const go: string[] = [];
    const other: string[] = [];

    for (const model of unique) {
      if (model.startsWith('opencode/')) {
        zen.push(model);
      } else if (model.startsWith('opencode-go/')) {
        go.push(model);
      } else {
        other.push(model);
      }
    }
    return { zen, go, other, all: unique };
  }, [activeModel, opencodeModels]);

  const showModelsSkeleton = opencodeModelsLoading && opencodeModels.length === 0;
  const isActiveInCatalog = groupedModels.all.includes(activeModel);
  const selectValue = customMode ? CUSTOM_OPTION_VALUE : activeModel;
  const isFallbackPresetOrCatalog =
    activeFallback === FALLBACK_AUTO ||
    activeFallback === FALLBACK_NONE ||
    groupedModels.all.includes(activeFallback);
  const fallbackSelectValue = customFallbackMode ? CUSTOM_OPTION_VALUE : activeFallback;
  const effectiveModelForTest =
    customMode && customModelInput.trim() ? customModelInput.trim() : activeModel;

  const handleModelSelectChange = (value: string) => {
    if (value === CUSTOM_OPTION_VALUE) {
      setCustomMode(true);
      setCustomModelInput(activeModel);
      return;
    }
    setCustomMode(false);
    if (value && value !== activeModel) {
      onSelectOpenCodeModel(value);
    }
  };

  const handleSaveCustomModel = async () => {
    const trimmed = customModelInput.trim();
    if (!trimmed) return;
    const saved = await onSaveCustomModel(trimmed);
    if (saved && customModelRef.current === customModelInput) setCustomMode(false);
  };

  const handleFallbackSelectChange = (value: string) => {
    if (value === CUSTOM_OPTION_VALUE) {
      setCustomFallbackMode(true);
      setCustomFallbackInput(
        activeFallback === FALLBACK_AUTO || activeFallback === FALLBACK_NONE ? '' : activeFallback,
      );
      return;
    }
    setCustomFallbackMode(false);
    if (value && value !== activeFallback) {
      onSelectFallbackModel(value);
    }
  };

  const handleSaveCustomFallbackModel = async () => {
    const trimmed = customFallbackInput.trim();
    if (!trimmed) return;
    const saved = await onSaveCustomFallbackModel(trimmed);
    if (saved && customFallbackRef.current === customFallbackInput) setCustomFallbackMode(false);
  };

  const handleSaveApiKey = async () => {
    if (isProhibitedOauthToken) return;
    const saved = await onSaveOpenCodeToken(tokenInput.trim());
    if (saved) setTokenInput((current) => (current === tokenInput ? '' : current));
  };

  const handleSaveGithubToken = async () => {
    const saved = await onSaveGithubToken(githubInput.trim());
    if (saved) setGithubInput((current) => (current === githubInput ? '' : current));
  };

  return (
    <>
      <section className="panel-card od-stack" style={{ '--od-gap': '18px' } as React.CSSProperties}>
        <div className="od-row" style={{ justifyContent: 'space-between', flexWrap: 'wrap' }}>
          <div className="od-row" style={{ '--od-gap': '12px' } as React.CSSProperties}>
            <div className="empty-state__icon" style={{ width: '44px', height: '44px' }}>
              <AppIcon name="opencode" size="22px" />
            </div>
            <div className="od-field">
              <span className="t-h2">{t('main_settings_ai_providers_title')}</span>
              <span className="t-caption">{t('main_settings_ai_providers_desc')}</span>
            </div>
          </div>
          <span className="status-badge" data-tone={isConnected ? 'ready' : 'idle'}>
            <AppIcon name={isConnected ? 'checkCircle' : 'circleDashed'} size="13px" />
            <span>{isConnected ? t('common_connected') : t('common_not_configured')}</span>
          </span>
        </div>

        {/* Provider selector */}
        <div className="ai-provider-grid" role="radiogroup" aria-label={t('main_settings_ai_providers_aria')}>
          {providers.map((prov) => {
            const selected = prov.id === activeProvider;
            const hasSavedKey = Boolean(settings.ai?.provider_keys_set?.[prov.id]);
            return (
              <button
                key={prov.id}
                type="button"
                role="radio"
                aria-checked={selected}
                className={`ai-provider-card ${selected ? 'ai-provider-card--active' : ''}`}
                data-testid={`${RecompilerrTestTags.MAIN_SETTINGS_AI_PROVIDER_PREFIX}${prov.id}`}
                onClick={() => {
                  setTokenInput('');
                  setCustomMode(false);
                  setCustomFallbackMode(false);
                  onSelectProvider(prov.id);
                }}
              >
                <div className="ai-provider-card__head">
                  <span className="t-title">{prov.name}</span>
                  {hasSavedKey ? (
                    <span className="status-badge" data-tone="ready">
                      <AppIcon name="key" size="11px" />
                    </span>
                  ) : null}
                </div>
                <div className="od-cluster" style={{ '--od-gap': '6px' } as React.CSSProperties}>
                  <span className="status-badge" data-tone={prov.cli_detected ? 'ready' : 'idle'}>
                    <AppIcon name="terminal" size="11px" />
                    <span>
                      {prov.cli_detected
                        ? t('main_settings_ai_cli_badge_ready', { bin: prov.cli_binary ?? 'cli' })
                        : t('main_settings_ai_cli_badge_missing')}
                    </span>
                  </span>
                  <span className="status-badge" data-tone="ready">
                    <AppIcon name="globe" size="11px" />
                    <span>{t('main_settings_ai_transport_api_short')}</span>
                  </span>
                </div>
              </button>
            );
          })}
        </div>

        {/* Transport selector (CLI vs Direct API) */}
        <div className="form-field">
          <span className="form-label">{t('main_settings_ai_transport_label')}</span>
          <div className="ai-transport-grid" role="group" aria-label={t('main_settings_ai_transport_label')}>
            <button
              type="button"
              className={`ai-transport-card ${activeTransport === 'cli' ? 'ai-transport-card--active' : ''}`}
              aria-pressed={activeTransport === 'cli'}
              data-testid={`${RecompilerrTestTags.MAIN_SETTINGS_AI_TRANSPORT_PREFIX}cli`}
              onClick={() => {
                setCustomFallbackMode(false);
                onSelectTransport('cli');
              }}
            >
              <div className="od-row" style={{ justifyContent: 'space-between', width: '100%' }}>
                <span className="od-row" style={{ '--od-gap': '6px' } as React.CSSProperties}>
                  <AppIcon name="terminal" size="15px" />
                  <strong className="t-title">{t('main_settings_ai_transport_cli_title')}</strong>
                </span>
                <span
                  className="status-badge"
                  data-tone={activeProviderInfo.cli_detected ? 'ready' : 'idle'}
                >
                  <span>
                    {activeProviderInfo.cli_detected
                      ? t('main_settings_ai_test_cli_yes')
                      : t('main_settings_ai_test_cli_no')}
                  </span>
                </span>
              </div>
              <span className="t-caption">{t('main_settings_ai_transport_cli_desc')}</span>
            </button>

            <button
              type="button"
              className={`ai-transport-card ${activeTransport === 'api' ? 'ai-transport-card--active' : ''}`}
              aria-pressed={activeTransport === 'api'}
              data-testid={`${RecompilerrTestTags.MAIN_SETTINGS_AI_TRANSPORT_PREFIX}api`}
              onClick={() => {
                setCustomFallbackMode(false);
                onSelectTransport('api');
              }}
            >
              <div className="od-row" style={{ justifyContent: 'space-between', width: '100%' }}>
                <span className="od-row" style={{ '--od-gap': '6px' } as React.CSSProperties}>
                  <AppIcon name="globe" size="15px" />
                  <strong className="t-title">{t('main_settings_ai_transport_api_title')}</strong>
                </span>
                <span className="status-badge" data-tone="ready">
                  <span>{t('main_settings_ai_transport_api_no_cli')}</span>
                </span>
              </div>
              <span className="t-caption">{t('main_settings_ai_transport_api_desc')}</span>
            </button>
          </div>
        </div>

        {/* Prominent ToS & Account-Ban Warning Banner */}
        <AiTosWarningBanner provider={activeProvider} transport={activeTransport} />

        {/* Provider-aware credential input */}
        <div className="form-field">
          <label className="form-label" htmlFor="opencode-token-input">
            {activeTransport === 'cli'
              ? t('main_settings_ai_key_label_cli', { provider: activeProviderInfo.name })
              : t('main_settings_ai_key_label_api', { provider: activeProviderInfo.name })}
          </label>
          <span id="opencode-token-hint" className="form-hint">
            {activeTransport === 'cli'
              ? t(CLI_SETUP_HINT_KEYS[activeProvider])
              : t(API_CONSOLE_HINT_KEYS[activeProvider])}
          </span>
          <div className="form-input-wrap">
            <input
              className="form-input t-mono"
              id="opencode-token-input"
              type={revealToken ? 'text' : 'password'}
              aria-describedby="opencode-token-hint"
              aria-invalid={isProhibitedOauthToken}
              placeholder={isKeySet ? maskedKey : KEY_PLACEHOLDERS[activeProvider]}
              data-testid={RecompilerrTestTags.MAIN_SETTINGS_AI_TOKEN_INPUT}
              value={tokenInput}
              onChange={(e) => setTokenInput(e.target.value)}
            />
            <button
              type="button"
              className="form-input-action"
              aria-label={t('main_settings_ai_reveal_token_aria')}
              onClick={() => setRevealToken((prev) => !prev)}
            >
              <AppIcon name={revealToken ? 'eyeOff' : 'eye'} size="16px" />
            </button>
          </div>
          {isProhibitedOauthToken ? (
            <div
              className="info-banner info-banner--error"
              role="alert"
              data-testid={RecompilerrTestTags.MAIN_SETTINGS_AI_OAUTH_BLOCKED_ERROR}
            >
              <span className="t-caption" style={{ color: 'var(--status-error-text)' }}>
                {t('common_error_ai_consumer_oauth_token_prohibited')}
              </span>
            </div>
          ) : null}
        </div>

        {/* Dynamic Model Selector */}
        <div className="form-field">
          <div className="od-row" style={{ justifyContent: 'space-between', flexWrap: 'wrap' }}>
            <label className="form-label" htmlFor="opencode-model-select">
              {t('main_settings_ai_provider_model_label', {
                provider: activeProviderInfo?.name ?? 'AI',
              })}
            </label>
            {opencodeModelsSource ? (
              <span
                className="status-badge"
                data-tone={
                  opencodeModelsSource === 'cli' || opencodeModelsSource === 'api'
                    ? 'ready'
                    : 'idle'
                }
              >
                <span className="t-mono">
                  {opencodeModelsSource === 'cli'
                    ? t('main_settings_ai_model_source_cli', { count: groupedModels.all.length })
                    : opencodeModelsSource === 'api'
                      ? t('main_settings_ai_model_source_api', { count: groupedModels.all.length })
                      : t('main_settings_ai_model_source_fallback')}
                </span>
              </span>
            ) : showModelsSkeleton ? (
              <div className="loading-region" aria-hidden="true">
                <SkeletonBlock width="130px" height="29px" radius="var(--radius-pill)" />
              </div>
            ) : null}
          </div>
          <span id="opencode-model-hint" className="form-hint">
            {t('main_settings_ai_model_hint')}
          </span>
          <div
            className="od-row"
            style={{ '--od-gap': '10px', flexWrap: 'wrap' } as React.CSSProperties}
          >
            {showModelsSkeleton ? (
              <div className="od-fill">
                <LoadingRegion
                  label={t('main_settings_ai_model_loading_aria')}
                  testId={RecompilerrTestTags.MAIN_SETTINGS_AI_MODEL_SKELETON}
                >
                  <SkeletonBlock height="42px" radius="var(--radius-input)" />
                </LoadingRegion>
              </div>
            ) : (
              <select
                id="opencode-model-select"
                className="form-select t-mono od-fill"
                aria-describedby="opencode-model-hint"
                data-testid={RecompilerrTestTags.MAIN_SETTINGS_AI_MODEL_SELECT}
                value={selectValue}
                onChange={(e) => handleModelSelectChange(e.target.value)}
              >
                {!isActiveInCatalog ? (
                  <option value={activeModel}>{activeModel}</option>
                ) : null}
                {groupedModels.zen.length > 0 ? (
                  <optgroup label={t('main_settings_ai_model_group_zen')}>
                    {groupedModels.zen.map((model) => (
                      <option key={model} value={model}>
                        {model}
                      </option>
                    ))}
                  </optgroup>
                ) : null}
                {groupedModels.go.length > 0 ? (
                  <optgroup label={t('main_settings_ai_model_group_go')}>
                    {groupedModels.go.map((model) => (
                      <option key={model} value={model}>
                        {model}
                      </option>
                    ))}
                  </optgroup>
                ) : null}
                {groupedModels.other.length > 0 ? (
                  <optgroup label={t('main_settings_ai_model_group_other')}>
                    {groupedModels.other.map((model) => (
                      <option key={model} value={model}>
                        {model}
                      </option>
                    ))}
                  </optgroup>
                ) : null}
                <option value={CUSTOM_OPTION_VALUE}>
                  {t('main_settings_ai_model_custom_option')}
                </option>
              </select>
            )}
            <AppButton
              variant="secondary"
              icon="refresh"
              iconSize="15px"
              loading={opencodeModelsLoading}
              aria-label={t('main_settings_ai_model_refresh_aria')}
              data-testid={RecompilerrTestTags.MAIN_SETTINGS_AI_MODEL_REFRESH_BTN}
              onClick={onRefreshModels}
            >
              <span>{t('main_settings_ai_model_refresh_btn')}</span>
            </AppButton>
          </div>

          {opencodeModelsFailed ? (
            <div
              className="info-banner info-banner--error"
              role="status"
              data-testid={RecompilerrTestTags.MAIN_SETTINGS_AI_MODEL_ERROR}
            >
              <span className="t-caption" style={{ color: 'var(--status-error-text)' }}>
                {t('main_settings_ai_model_error')}
              </span>
            </div>
          ) : null}

          {customMode ? (
            <div
              className="od-row"
              style={{ '--od-gap': '10px', marginTop: '8px', flexWrap: 'wrap' } as React.CSSProperties}
            >
              <input
                type="text"
                className="form-input t-mono od-fill"
                data-testid={RecompilerrTestTags.MAIN_SETTINGS_AI_MODEL_CUSTOM_INPUT}
                placeholder={
                  activeProvider === 'opencode'
                    ? t('main_settings_ai_model_custom_placeholder')
                    : t('main_settings_ai_model_custom_placeholder_provider', {
                        example: activeProviderInfo.default_model,
                      })
                }
                value={customModelInput}
                onChange={(e) => setCustomModelInput(e.target.value)}
                onKeyDown={(e) => {
                  if (e.key === 'Enter') {
                    e.preventDefault();
                    void handleSaveCustomModel();
                  }
                }}
              />
              <AppButton
                variant="secondary"
                loading={isSavingModel}
                disabled={!customModelInput.trim()}
                data-testid={RecompilerrTestTags.MAIN_SETTINGS_AI_MODEL_CUSTOM_SAVE}
                onClick={() => void handleSaveCustomModel()}
              >
                <span>{t('main_settings_ai_model_custom_save')}</span>
              </AppButton>
            </div>
          ) : null}
        </div>

        {showOpenCodeFallback ? (
          <div className="form-field">
            <label className="form-label" htmlFor="opencode-fallback-model-select">
              {t('main_settings_ai_fallback_label')}
            </label>
            <span id="opencode-fallback-model-hint" className="form-hint">
              {t('main_settings_ai_fallback_hint')}
            </span>
            {showModelsSkeleton ? (
              <LoadingRegion
                label={t('main_settings_ai_fallback_loading_aria')}
                testId={RecompilerrTestTags.MAIN_SETTINGS_AI_FALLBACK_SKELETON}
              >
                <SkeletonBlock height="42px" radius="var(--radius-input)" />
              </LoadingRegion>
            ) : (
              <select
                id="opencode-fallback-model-select"
                className="form-select t-mono"
                aria-describedby="opencode-fallback-model-hint"
                data-testid={RecompilerrTestTags.MAIN_SETTINGS_AI_FALLBACK_SELECT}
                value={fallbackSelectValue}
                onChange={(e) => handleFallbackSelectChange(e.target.value)}
              >
                <option value={FALLBACK_AUTO}>{t('main_settings_ai_fallback_option_auto')}</option>
                <option value={FALLBACK_NONE}>{t('main_settings_ai_fallback_option_none')}</option>
                {!isFallbackPresetOrCatalog ? (
                  <option value={activeFallback}>{activeFallback}</option>
                ) : null}
                {groupedModels.zen.length > 0 ? (
                  <optgroup label={t('main_settings_ai_model_group_zen')}>
                    {groupedModels.zen.map((model) => (
                      <option key={model} value={model}>
                        {model}
                      </option>
                    ))}
                  </optgroup>
                ) : null}
                {groupedModels.go.length > 0 ? (
                  <optgroup label={t('main_settings_ai_model_group_go')}>
                    {groupedModels.go.map((model) => (
                      <option key={model} value={model}>
                        {model}
                      </option>
                    ))}
                  </optgroup>
                ) : null}
                {groupedModels.other.length > 0 ? (
                  <optgroup label={t('main_settings_ai_model_group_other')}>
                    {groupedModels.other.map((model) => (
                      <option key={model} value={model}>
                        {model}
                      </option>
                    ))}
                  </optgroup>
                ) : null}
                <option value={CUSTOM_OPTION_VALUE}>
                  {t('main_settings_ai_model_custom_option')}
                </option>
              </select>
            )}

            {customFallbackMode ? (
              <div
                className="od-row"
                style={{ '--od-gap': '10px', marginTop: '8px', flexWrap: 'wrap' } as React.CSSProperties}
              >
                <input
                  type="text"
                  className="form-input t-mono od-fill"
                  data-testid={RecompilerrTestTags.MAIN_SETTINGS_AI_FALLBACK_CUSTOM_INPUT}
                  placeholder={t('main_settings_ai_model_custom_placeholder')}
                  value={customFallbackInput}
                  onChange={(e) => setCustomFallbackInput(e.target.value)}
                  onKeyDown={(e) => {
                    if (e.key === 'Enter') {
                      e.preventDefault();
                      void handleSaveCustomFallbackModel();
                    }
                  }}
                />
                <AppButton
                  variant="secondary"
                  loading={isSavingFallbackModel}
                  disabled={!customFallbackInput.trim()}
                  data-testid={RecompilerrTestTags.MAIN_SETTINGS_AI_FALLBACK_CUSTOM_SAVE}
                  onClick={() => void handleSaveCustomFallbackModel()}
                >
                  <span>{t('main_settings_ai_fallback_custom_save')}</span>
                </AppButton>
              </div>
            ) : null}
          </div>
        ) : null}

        {/* Actions & Live Connection Test */}
        <div className="od-cluster" style={{ '--od-gap': '12px' } as React.CSSProperties}>
          <AppButton
            variant="primary"
            icon="sparkles"
            iconSize="15px"
            loading={aiTestLoading}
            disabled={isProhibitedOauthToken}
            data-testid={RecompilerrTestTags.MAIN_SETTINGS_AI_TEST_BTN}
            onClick={() => onTestOpenCode(tokenInput.trim() || undefined, effectiveModelForTest)}
          >
            <span>{t('main_settings_ai_test_btn')}</span>
          </AppButton>
          <AppButton
            variant="secondary"
            loading={isSavingOpenCodeToken}
            disabled={!tokenInput.trim() || isProhibitedOauthToken}
            data-testid={RecompilerrTestTags.MAIN_SETTINGS_AI_TOKEN_SAVE}
            onClick={() => void handleSaveApiKey()}
          >
            <span>{t('main_settings_ai_save_btn')}</span>
          </AppButton>
          {aiTestResult ? (
            <span className="status-badge" data-tone={aiTestResult.ok ? 'ready' : 'error'}>
              <AppIcon name={aiTestResult.ok ? 'check' : 'alertCircle'} size="13px" />
              <span>
                {aiTestResult.ok
                  ? t('main_settings_ai_test_ok', { ms: aiTestResult.latency_ms })
                  : aiTestResult.message || t('main_settings_ai_test_fail')}
              </span>
            </span>
          ) : null}
          {aiTestResult ? (
            <span className="status-badge" data-tone={aiTestResult.cli_detected ? 'ready' : 'idle'}>
              <span>
                {aiTestResult.cli_detected
                  ? t('main_settings_ai_test_cli_yes')
                  : t('main_settings_ai_test_cli_no')}
              </span>
            </span>
          ) : null}
        </div>
      </section>

      <AiUsageCard
        provider={activeProvider}
        usage={opencodeUsage}
        loading={opencodeUsageLoading}
        failed={opencodeUsageFailed}
        onRefresh={onRefreshUsage}
      />

      <section className="panel-card od-stack" style={{ '--od-gap': '14px' } as React.CSSProperties}>
        <h2 className="t-h2">{t('main_settings_ai_github_title')}</h2>
        <div className="form-field">
          <label className="form-label" htmlFor="github-pat-input">
            {t('main_settings_ai_github_label')}
          </label>
          <span id="github-pat-hint" className="form-hint">
            {t('main_settings_ai_github_hint')}
          </span>
          <div className="form-input-wrap">
            <input
              className="form-input t-mono"
              id="github-pat-input"
              type={revealGithub ? 'text' : 'password'}
              aria-describedby="github-pat-hint"
              placeholder={
                settings.github_token_set
                  ? settings.github_token_masked
                  : t('main_settings_ai_github_placeholder')
              }
              data-testid={RecompilerrTestTags.MAIN_SETTINGS_AI_GITHUB_INPUT}
              value={githubInput}
              onChange={(e) => setGithubInput(e.target.value)}
            />
            <button
              type="button"
              className="form-input-action"
              aria-label={t('main_settings_ai_reveal_token_aria')}
              onClick={() => setRevealGithub((prev) => !prev)}
            >
              <AppIcon name={revealGithub ? 'eyeOff' : 'eye'} size="16px" />
            </button>
          </div>
        </div>
        <div>
          <AppButton
            variant="secondary"
            loading={isSavingGithubToken}
            disabled={!githubInput.trim()}
            data-testid={RecompilerrTestTags.MAIN_SETTINGS_AI_GITHUB_SAVE}
            onClick={() => void handleSaveGithubToken()}
          >
            <span>{t('common_save')}</span>
          </AppButton>
        </div>
      </section>
    </>
  );
}
