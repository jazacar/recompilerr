import type { AiProviderId } from '../../../../data/model/AiProviderId';
import type { AiUsageResponse } from '../../../../data/model/AiUsageResponse';
import type { OpenCodeQuotaWindow } from '../../../../data/model/OpenCodeQuotaWindow';
import type { OpenCodeUsageResponse } from '../../../../data/model/OpenCodeUsageResponse';
import { useI18n } from '../../../../i18n/useI18n';
import { FormatHelper } from '../../../../util/FormatHelper';
import { RecompilerrTestTags } from '../../../../util/RecompilerrTestTags';
import { AppButton } from '../../../components/AppButton';
import { AppIcon } from '../../../components/AppIcon';
import { OpenCodeUsageSkeleton } from './OpenCodeUsageSkeleton';

type QuotaTone = 'ready' | 'update' | 'error';

function resolveQuotaTone(window: OpenCodeQuotaWindow): QuotaTone {
  const status = window.status.toLowerCase();
  if (status === 'exceeded' || status === 'blocked' || window.remaining_percent <= 15) {
    return 'error';
  }
  if (status === 'warning' || window.remaining_percent <= 40) {
    return 'update';
  }
  return 'ready';
}

function formatPercent(value: number): string {
  const clamped = Math.max(0, Math.min(100, value));
  return Number.isInteger(clamped) ? `${clamped}%` : `${clamped.toFixed(1)}%`;
}

export function AiUsageCard({
  provider,
  usage,
  loading,
  failed,
  onRefresh,
}: {
  provider: AiProviderId;
  usage: AiUsageResponse | OpenCodeUsageResponse | null;
  loading: boolean;
  failed: boolean;
  onRefresh: () => void;
}) {
  const { t, lang } = useI18n();

  const quotaEntries: Array<{
    key: string;
    labelKey: string;
    testId: string;
    window: OpenCodeQuotaWindow | null | undefined;
  }> = [
    {
      key: '5h',
      labelKey: 'main_settings_ai_usage_5h',
      testId: RecompilerrTestTags.MAIN_SETTINGS_AI_QUOTA_5H,
      window: usage?.rolling_5h,
    },
    {
      key: 'weekly',
      labelKey: 'main_settings_ai_usage_weekly',
      testId: RecompilerrTestTags.MAIN_SETTINGS_AI_QUOTA_WEEKLY,
      window: usage?.weekly,
    },
    {
      key: 'monthly',
      labelKey: 'main_settings_ai_usage_monthly',
      testId: RecompilerrTestTags.MAIN_SETTINGS_AI_QUOTA_MONTHLY,
      window: usage?.monthly,
    },
  ];

  const hasAnyQuota = quotaEntries.some((entry) => entry.window != null);
  const localStats = usage?.local_stats ?? null;
  const aiUsage = usage as AiUsageResponse | null;
  const hasKeyBudget =
    aiUsage?.key_usage_usd != null ||
    aiUsage?.key_limit_usd != null ||
    aiUsage?.key_remaining_usd != null;

  return (
    <section
      className="panel-card od-stack"
      style={{ '--od-gap': '18px' } as React.CSSProperties}
      data-testid={RecompilerrTestTags.MAIN_SETTINGS_AI_USAGE_CARD}
    >
      <div className="od-row" style={{ justifyContent: 'space-between', flexWrap: 'wrap' }}>
        <div className="od-field">
          <div
            className="od-row"
            style={{ '--od-gap': '10px', flexWrap: 'wrap' } as React.CSSProperties}
          >
            <h2 className="t-h2">
              {provider === 'opencode'
                ? t('main_settings_ai_usage_title')
                : t('main_settings_ai_usage_generic_title')}
            </h2>
            {usage?.quota_available ? (
              <span className="status-badge" data-tone="ready">
                <AppIcon name="sparkles" size="12px" />
                <span>
                  {usage.quota_source === 'simulated'
                    ? t('main_settings_ai_usage_source_sim')
                    : usage.quota_source === 'openrouter-key'
                      ? t('main_settings_ai_usage_source_openrouter')
                      : t('main_settings_ai_usage_source_go')}
                </span>
              </span>
            ) : null}
          </div>
          <span className="t-caption">
            {provider === 'opencode'
              ? t('main_settings_ai_usage_desc')
              : provider === 'openrouter'
                ? t('main_settings_ai_usage_desc_openrouter')
                : t('main_settings_ai_usage_desc_provider')}
          </span>
        </div>

        <AppButton
          variant="secondary"
          size="sm"
          icon="refresh"
          iconSize="14px"
          loading={loading}
          data-testid={RecompilerrTestTags.MAIN_SETTINGS_AI_USAGE_REFRESH_BTN}
          onClick={onRefresh}
        >
          <span>{t('main_settings_ai_usage_refresh')}</span>
        </AppButton>
      </div>

      {failed ? (
        <div
          className="info-banner info-banner--error"
          role="status"
          data-testid={RecompilerrTestTags.MAIN_SETTINGS_AI_USAGE_ERROR}
        >
          <span className="t-caption" style={{ color: 'var(--status-error-text)' }}>
            {t('main_settings_ai_usage_error')}
          </span>
        </div>
      ) : null}

      {loading && !usage ? (
        <OpenCodeUsageSkeleton />
      ) : hasKeyBudget ? (
        <div className="usage-stats-grid">
          {aiUsage?.key_usage_usd != null ? (
            <div className="usage-stat">
              <span className="usage-stat__label">{t('main_settings_ai_usage_key_spent')}</span>
              <span className="usage-stat__value t-mono">
                {FormatHelper.formatCurrencyUsd(aiUsage.key_usage_usd, lang)}
              </span>
            </div>
          ) : null}
          {aiUsage?.key_remaining_usd != null ? (
            <div className="usage-stat">
              <span className="usage-stat__label">{t('main_settings_ai_usage_key_remaining')}</span>
              <span className="usage-stat__value t-mono">
                {FormatHelper.formatCurrencyUsd(aiUsage.key_remaining_usd, lang)}
              </span>
            </div>
          ) : null}
          {aiUsage?.key_limit_usd != null ? (
            <div className="usage-stat">
              <span className="usage-stat__label">{t('main_settings_ai_usage_key_limit')}</span>
              <span className="usage-stat__value t-mono">
                {FormatHelper.formatCurrencyUsd(aiUsage.key_limit_usd, lang)}
              </span>
            </div>
          ) : null}
        </div>
      ) : hasAnyQuota ? (
        <div className="quota-grid">
          {quotaEntries.map(({ key, labelKey, testId, window }) => {
            if (!window) return null;
            const tone = resolveQuotaTone(window);
            const countdown = FormatHelper.formatResetCountdown(window.resets_at, lang);
            const labelId = `opencode-quota-label-${key}`;
            const statusLabel =
              tone === 'error'
                ? t('main_settings_ai_usage_status_critical')
                : tone === 'update'
                  ? t('main_settings_ai_usage_status_low')
                  : t('main_settings_ai_usage_status_ok');

            return (
              <div className="quota-card" key={key} data-testid={testId}>
                <div className="quota-card__head">
                  <span id={labelId} className="quota-card__title">
                    {t(labelKey)}
                  </span>
                  <span className="status-badge" data-tone={tone}>
                    <span>{statusLabel}</span>
                  </span>
                </div>

                <div className="quota-card__metric">
                  <span className="quota-card__remaining t-mono">
                    {formatPercent(window.remaining_percent)}
                  </span>
                  <span className="quota-card__remaining-label">
                    {t('main_settings_ai_usage_remaining')}
                  </span>
                </div>

                <progress
                  className="quota-meter"
                  data-tone={tone}
                  value={Math.max(0, Math.min(100, window.remaining_percent))}
                  max={100}
                  aria-labelledby={labelId}
                />

                <div className="quota-card__foot">
                  <span className="t-mono">
                    {t('main_settings_ai_usage_used', { pct: formatPercent(window.used_percent) })}
                  </span>
                  <span className="od-truncate" title={window.resets_at ?? undefined}>
                    {countdown
                      ? t('main_settings_ai_usage_resets_in', { time: countdown })
                      : t('main_settings_ai_usage_resets_soon')}
                  </span>
                </div>
              </div>
            );
          })}
        </div>
      ) : failed ? null : (
        <div className="info-banner" role="status">
          <div
            className="od-row"
            style={{ '--od-gap': '10px', alignItems: 'flex-start' } as React.CSSProperties}
          >
            <AppIcon name="info" size="16px" />
            <span className="t-caption" style={{ color: 'var(--text-secondary)' }}>
              {usage?.quota_message || t('main_settings_ai_usage_unavailable')}
            </span>
          </div>
        </div>
      )}

      {localStats ? (
        <div
          className="od-stack"
          style={{ '--od-gap': '10px' } as React.CSSProperties}
          data-testid={RecompilerrTestTags.MAIN_SETTINGS_AI_LOCAL_STATS}
        >
          <span className="t-caption" style={{ fontWeight: 600 }}>
            {t('main_settings_ai_usage_local_title')}
          </span>
          <div className="usage-stats-grid">
            <div className="usage-stat">
              <span className="usage-stat__label">{t('main_settings_ai_usage_local_sessions')}</span>
              <span className="usage-stat__value t-mono">
                {FormatHelper.formatCompactNumber(localStats.sessions, lang)}
              </span>
            </div>
            <div className="usage-stat">
              <span className="usage-stat__label">{t('main_settings_ai_usage_local_prompts')}</span>
              <span className="usage-stat__value t-mono">
                {FormatHelper.formatCompactNumber(localStats.prompts, lang)}
              </span>
            </div>
            <div className="usage-stat">
              <span className="usage-stat__label">{t('main_settings_ai_usage_local_tokens')}</span>
              <span className="usage-stat__value t-mono">
                {FormatHelper.formatCompactNumber(
                  localStats.input_tokens + localStats.output_tokens + localStats.reasoning_tokens,
                  lang,
                )}
              </span>
            </div>
            <div className="usage-stat">
              <span className="usage-stat__label">{t('main_settings_ai_usage_local_cache')}</span>
              <span className="usage-stat__value t-mono">
                {FormatHelper.formatCompactNumber(localStats.cache_read_tokens, lang)}
              </span>
            </div>
            <div className="usage-stat">
              <span className="usage-stat__label">{t('main_settings_ai_usage_local_cost')}</span>
              <span className="usage-stat__value t-mono">
                {FormatHelper.formatCurrencyUsd(localStats.cost_usd, lang)}
              </span>
            </div>
          </div>
        </div>
      ) : null}
    </section>
  );
}
