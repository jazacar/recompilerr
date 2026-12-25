import { useMemo, useRef, useState } from 'react';
import type { AppSettings } from '../../../../data/model/AppSettings';
import type { OpenCodeUsageResponse } from '../../../../data/model/OpenCodeUsageResponse';
import type { TestOpenCodeResult } from '../../../../data/model/TestOpenCodeResult';
import { useI18n } from '../../../../i18n/useI18n';
import { RecompilerrTestTags } from '../../../../util/RecompilerrTestTags';
import { AppButton } from '../../../components/AppButton';
import { AppIcon } from '../../../components/AppIcon';
import { LoadingRegion } from '../../../components/LoadingRegion';
import { SkeletonBlock } from '../../../components/SkeletonBlock';
import { OpenCodeUsageCard } from './OpenCodeUsageCard';

const CUSTOM_OPTION_VALUE = '__custom__';
const DEFAULT_MODEL = 'opencode/big-pickle';

export function AiSettingsTab({
  settings,
  opencodeModels,
  opencodeModelsSource,
  opencodeModelsLoading,
  opencodeModelsFailed,
  opencodeUsage,
  opencodeUsageLoading,
  opencodeUsageFailed,
  isSavingOpenCodeToken,
  isSavingModel,
  isSavingGithubToken,
  aiTestLoading,
  aiTestResult,
  onSaveOpenCodeToken,
  onSelectOpenCodeModel,
  onSaveCustomModel,
  onRefreshModels,
  onRefreshUsage,
  onTestOpenCode,
  onSaveGithubToken,
}: {
  settings: AppSettings;
  opencodeModels: string[];
  opencodeModelsSource: string | null;
  opencodeModelsLoading: boolean;
  opencodeModelsFailed: boolean;
  opencodeUsage: OpenCodeUsageResponse | null;
  opencodeUsageLoading: boolean;
  opencodeUsageFailed: boolean;
  isSavingOpenCodeToken: boolean;
  isSavingModel: boolean;
  isSavingGithubToken: boolean;
  aiTestLoading: boolean;
  aiTestResult: TestOpenCodeResult | null;
  onSaveOpenCodeToken: (token: string) => Promise<boolean>;
  onSelectOpenCodeModel: (model: string) => void;
  onSaveCustomModel: (model: string) => Promise<boolean>;
  onRefreshModels: () => void;
  onRefreshUsage: () => void;
  onTestOpenCode: (token?: string, model?: string) => void;
  onSaveGithubToken: (token: string) => Promise<boolean>;
}) {
  const { t } = useI18n();
  const [opencodeInput, setOpencodeInput] = useState('');
  const [githubInput, setGithubInput] = useState('');
  const [revealOpenCode, setRevealOpenCode] = useState(false);
  const [revealGithub, setRevealGithub] = useState(false);
  const [customMode, setCustomMode] = useState(false);
  const [customModelInput, setCustomModelInput] = useState('');
  const customModelRef = useRef(customModelInput);
  customModelRef.current = customModelInput;

  const activeModel = settings.opencode_model?.trim() || DEFAULT_MODEL;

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

  // The fields keep what was typed while the server was saving, and everything if it fails
  const handleSaveCustomModel = async () => {
    const trimmed = customModelInput.trim();
    if (!trimmed) return;
    const saved = await onSaveCustomModel(trimmed);
    if (saved && customModelRef.current === customModelInput) setCustomMode(false);
  };

  const handleSaveOpenCodeToken = async () => {
    const saved = await onSaveOpenCodeToken(opencodeInput.trim());
    if (saved) setOpencodeInput((current) => (current === opencodeInput ? '' : current));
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
              <span className="t-h2">{t('main_settings_ai_opencode_title')}</span>
              <span className="t-caption">{t('main_settings_ai_opencode_desc')}</span>
            </div>
          </div>
          <span
            className="status-badge"
            data-tone={settings.opencode_connected ? 'ready' : 'idle'}
          >
            <AppIcon
              name={settings.opencode_connected ? 'checkCircle' : 'circleDashed'}
              size="13px"
            />
            <span>
              {settings.opencode_connected
                ? t('common_connected')
                : t('common_not_configured')}
            </span>
          </span>
        </div>

        <div className="form-field">
          <label className="form-label" htmlFor="opencode-token-input">
            {t('main_settings_ai_opencode_token_label')}
          </label>
          <span id="opencode-token-hint" className="form-hint">
            {t('main_settings_ai_opencode_token_hint')}
          </span>
          <div className="form-input-wrap">
            <input
              className="form-input t-mono"
              id="opencode-token-input"
              type={revealOpenCode ? 'text' : 'password'}
              aria-describedby="opencode-token-hint"
              placeholder={
                settings.opencode_token_set
                  ? settings.opencode_token_masked
                  : t('main_settings_ai_opencode_token_placeholder')
              }
              data-testid={RecompilerrTestTags.MAIN_SETTINGS_AI_TOKEN_INPUT}
              value={opencodeInput}
              onChange={(e) => setOpencodeInput(e.target.value)}
            />
            <button
              type="button"
              className="form-input-action"
              aria-label={t('main_settings_ai_reveal_token_aria')}
              onClick={() => setRevealOpenCode((prev) => !prev)}
            >
              <AppIcon name={revealOpenCode ? 'eyeOff' : 'eye'} size="16px" />
            </button>
          </div>
        </div>

        <div className="form-field">
          <div className="od-row" style={{ justifyContent: 'space-between', flexWrap: 'wrap' }}>
            <label className="form-label" htmlFor="opencode-model-select">
              {t('main_settings_ai_model_label')}
            </label>
            {opencodeModelsSource ? (
              <span
                className="status-badge"
                data-tone={opencodeModelsSource === 'cli' ? 'ready' : 'idle'}
              >
                <span className="t-mono">
                  {opencodeModelsSource === 'cli'
                    ? t('main_settings_ai_model_source_cli', { count: groupedModels.all.length })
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
          <div className="od-row" style={{ '--od-gap': '10px', flexWrap: 'wrap' } as React.CSSProperties}>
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
                <option value={CUSTOM_OPTION_VALUE}>{t('main_settings_ai_model_custom_option')}</option>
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
                placeholder={t('main_settings_ai_model_custom_placeholder')}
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

        <div className="od-cluster" style={{ '--od-gap': '12px' } as React.CSSProperties}>
          <AppButton
            variant="primary"
            icon="sparkles"
            iconSize="15px"
            loading={aiTestLoading}
            data-testid={RecompilerrTestTags.MAIN_SETTINGS_AI_TEST_BTN}
            onClick={() => onTestOpenCode(opencodeInput.trim() || undefined, effectiveModelForTest)}
          >
            <span>{t('main_settings_ai_test_btn')}</span>
          </AppButton>
          <AppButton
            variant="secondary"
            loading={isSavingOpenCodeToken}
            disabled={!opencodeInput.trim()}
            data-testid={RecompilerrTestTags.MAIN_SETTINGS_AI_TOKEN_SAVE}
            onClick={() => void handleSaveOpenCodeToken()}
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

        <div
          className="panel-card panel-card--compact"
          style={{ borderStyle: 'dashed', background: 'var(--bg-canvas)' }}
        >
          <div className="od-row" style={{ justifyContent: 'space-between', flexWrap: 'wrap' }}>
            <div className="od-field">
              <span className="t-title">{t('main_settings_ai_more_title')}</span>
              <span className="t-caption">{t('main_settings_ai_more_desc')}</span>
            </div>
            <span className="status-badge" data-tone="idle">
              {t('common_coming_soon')}
            </span>
          </div>
        </div>
      </section>

      <OpenCodeUsageCard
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
