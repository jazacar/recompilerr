import type { WebdavConfig } from '../../../../data/model/WebdavConfig';
import { useI18n } from '../../../../i18n/useI18n';
import { RecompilerrTestTags } from '../../../../util/RecompilerrTestTags';

export function WebdavConnectionSummary({ webdav }: { webdav: WebdavConfig }) {
  const { t } = useI18n();
  const rows = [
    { label: t('main_settings_webdav_url_label'), value: webdav.url },
    { label: t('main_settings_webdav_username_label'), value: webdav.username },
    { label: t('main_settings_webdav_folder_label'), value: webdav.root_folder },
    ...(webdav.ca_certificate
      ? [{ label: t('main_settings_webdav_summary_certificate'), value: t('common_yes') }]
      : []),
  ];

  return (
    <>
      <dl className="webdav-summary" data-testid={RecompilerrTestTags.MAIN_SETTINGS_WEBDAV_SUMMARY}>
        {rows.map((row) => (
          <div key={row.label}>
            <dt className="t-caption">{row.label}</dt>
            <dd className="t-body">{row.value}</dd>
          </div>
        ))}
      </dl>
      {/^http:\/\//i.test(webdav.url) ? (
        <div
          className="info-banner"
          data-testid={RecompilerrTestTags.MAIN_SETTINGS_WEBDAV_HTTP_WARNING}
        >
          <span className="t-caption" style={{ color: 'var(--text-primary)' }}>
            {t('main_settings_webdav_http_warning')}
          </span>
        </div>
      ) : null}
    </>
  );
}
