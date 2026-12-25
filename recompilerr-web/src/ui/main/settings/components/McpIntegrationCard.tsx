import type { AppSettings } from '../../../../data/model/AppSettings';
import { useI18n } from '../../../../i18n/useI18n';
import { RecompilerrTestTags } from '../../../../util/RecompilerrTestTags';
import { copyToClipboard } from '../../../../util/copyToClipboard';
import { AppButton } from '../../../components/AppButton';
import { AppIcon } from '../../../components/AppIcon';
import { useToast } from '../../../components/useToast';

export function McpIntegrationCard({ settings }: { settings: AppSettings }) {
  const { t } = useI18n();
  const { showToast } = useToast();

  const origin =
    typeof window !== 'undefined' && window.location?.origin
      ? window.location.origin
      : 'http://localhost:8080';
  const mcpUrl = `${origin}/api/v1/mcp`;
  const openApiUrl = `${origin}/api/v1/openapi.json`;
  const authRequired = settings.api_auth_required !== false;

  const mcpSnippet = JSON.stringify(
    {
      mcpServers: {
        recompilerr: authRequired
          ? {
              url: mcpUrl,
              headers: {
                Authorization: 'Bearer rcp_YOUR_API_TOKEN',
              },
            }
          : {
              url: mcpUrl,
            },
      },
    },
    null,
    2,
  );

  const curlSnippet = authRequired
    ? `curl -s "${origin}/api/v1/games" -H "Authorization: Bearer rcp_YOUR_API_TOKEN"`
    : `curl -s "${origin}/api/v1/games"`;

  const copyText = async (value: string) => {
    const copied = await copyToClipboard(value);
    if (copied) {
      showToast(t('main_settings_api_copied_snippet'), 'success');
    } else {
      showToast(t('main_settings_api_token_copy_failed'), 'warning');
    }
  };

  return (
    <section
      className="panel-card od-stack"
      style={{ '--od-gap': '14px' } as React.CSSProperties}
      data-testid={RecompilerrTestTags.MAIN_SETTINGS_API_MCP_CARD}
    >
      <div className="od-row" style={{ '--od-gap': '10px' } as React.CSSProperties}>
        <AppIcon name="terminal" size="20px" />
        <div className="od-field">
          <h2 className="t-h2">{t('main_settings_api_mcp_title')}</h2>
          <p className="t-caption">{t('main_settings_api_mcp_desc')}</p>
        </div>
      </div>

      <div className="od-stack" style={{ '--od-gap': '8px' } as React.CSSProperties}>
        <div className="od-row" style={{ justifyContent: 'space-between', flexWrap: 'wrap', gap: '8px' }}>
          <span className="t-caption">{t('main_settings_api_mcp_endpoint_label')}</span>
          <code className="t-mono" style={{ fontSize: '0.75rem' }}>
            {mcpUrl}
          </code>
        </div>
        <div className="od-row" style={{ justifyContent: 'space-between', flexWrap: 'wrap', gap: '8px' }}>
          <span className="t-caption">{t('main_settings_api_openapi_label')}</span>
          <code className="t-mono" style={{ fontSize: '0.75rem' }}>
            {openApiUrl}
          </code>
        </div>
      </div>

      <div className="od-stack" style={{ '--od-gap': '8px' } as React.CSSProperties}>
        <div className="od-row" style={{ justifyContent: 'space-between' }}>
          <span className="form-label">{t('main_settings_api_mcp_config_label')}</span>
          <AppButton
            variant="ghost"
            size="sm"
            icon="copy"
            iconSize="14px"
            onClick={() => void copyText(mcpSnippet)}
          >
            <span>{t('main_settings_api_copy')}</span>
          </AppButton>
        </div>
        <pre
          className="panel-card panel-card--compact t-mono"
          style={{
            background: 'var(--bg-elevated)',
            fontSize: '0.75rem',
            overflowX: 'auto',
            margin: 0,
          }}
          data-testid={RecompilerrTestTags.MAIN_SETTINGS_API_MCP_SNIPPET}
        >
          {mcpSnippet}
        </pre>
      </div>

      <div className="od-stack" style={{ '--od-gap': '8px' } as React.CSSProperties}>
        <div className="od-row" style={{ justifyContent: 'space-between' }}>
          <span className="form-label">{t('main_settings_api_curl_label')}</span>
          <AppButton
            variant="ghost"
            size="sm"
            icon="copy"
            iconSize="14px"
            onClick={() => void copyText(curlSnippet)}
          >
            <span>{t('main_settings_api_copy')}</span>
          </AppButton>
        </div>
        <pre
          className="panel-card panel-card--compact t-mono"
          style={{
            background: 'var(--bg-elevated)',
            fontSize: '0.75rem',
            overflowX: 'auto',
            margin: 0,
          }}
          data-testid={RecompilerrTestTags.MAIN_SETTINGS_API_CURL_SNIPPET}
        >
          {curlSnippet}
        </pre>
      </div>
    </section>
  );
}
