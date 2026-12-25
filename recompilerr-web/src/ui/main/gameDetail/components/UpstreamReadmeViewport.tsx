import { useI18n } from '../../../../i18n/useI18n';
import { RecompilerrTestTags } from '../../../../util/RecompilerrTestTags';
import { AppIcon } from '../../../components/AppIcon';

export function UpstreamReadmeViewport({
  readmeHtml,
  repoUrl,
}: {
  readmeHtml?: string | null;
  repoUrl: string;
}) {
  const { t } = useI18n();

  if (!readmeHtml || !readmeHtml.trim()) {
    return (
      <div
        className="upstream-readme-empty"
        data-testid={RecompilerrTestTags.MAIN_GAME_DETAIL_UPSTREAM_README}
      >
        <p className="t-caption">{t('main_game_detail_upstream_readme_empty')}</p>
        <a
          href={repoUrl}
          target="_blank"
          rel="noopener noreferrer"
          className="upstream-link-pill"
        >
          <AppIcon name="bookOpen" size="13px" />
          <span>{t('main_game_detail_upstream_open_readme')}</span>
          <AppIcon name="externalLink" size="11px" />
        </a>
      </div>
    );
  }

  return (
    <div
      className="upstream-readme-viewport"
      data-testid={RecompilerrTestTags.MAIN_GAME_DETAIL_UPSTREAM_README}
      // HTML is strictly allowlist-sanitized server-side (scripts, iframes, event handlers, and unsafe schemes stripped)
      dangerouslySetInnerHTML={{ __html: readmeHtml }}
    />
  );
}
