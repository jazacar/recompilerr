import { useI18n } from '../../../../i18n/useI18n';
import { RecompilerrTestTags } from '../../../../util/RecompilerrTestTags';
import { AppIcon } from '../../../components/AppIcon';

export function UpstreamHomepageFrame({
  homepageUrl,
  projectName,
}: {
  homepageUrl: string;
  projectName: string;
}) {
  const { t } = useI18n();
  let isCrossOrigin = false;
  try {
    const parsed = new URL(homepageUrl);
    isCrossOrigin =
      parsed.protocol === 'https:' && parsed.origin !== window.location.origin;
  } catch {
    isCrossOrigin = false;
  }

  return (
    <div
      className="upstream-homepage-frame"
      data-testid={RecompilerrTestTags.MAIN_GAME_DETAIL_UPSTREAM_HOMEPAGE_FRAME}
    >
      <div className="upstream-homepage-frame__bar">
        <span className="t-mono od-truncate">{homepageUrl}</span>
        <a
          href={homepageUrl}
          target="_blank"
          rel="noopener noreferrer"
          className="upstream-link-pill"
        >
          <span>{t('main_game_detail_upstream_open_homepage')}</span>
          <AppIcon name="externalLink" size="11px" />
        </a>
      </div>
      {isCrossOrigin ? (
        <iframe
          title={t('main_game_detail_upstream_homepage_iframe_title', { project: projectName })}
          src={homepageUrl}
          sandbox="allow-scripts"
          referrerPolicy="no-referrer"
          loading="lazy"
          className="upstream-homepage-frame__iframe"
        />
      ) : null}
    </div>
  );
}
