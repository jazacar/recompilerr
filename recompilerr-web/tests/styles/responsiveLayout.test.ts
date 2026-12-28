import { describe, expect, it } from 'vitest';

const styleFiles = import.meta.glob<string>('../../src/styles/*.css', {
  query: '?raw',
  import: 'default',
  eager: true,
});

function stripCssComments(css: string): string {
  return css.replace(/\/\*[\s\S]*?\*\//g, '');
}

function getCssRuleBody(css: string, selector: string): string | null {
  const cleaned = stripCssComments(css);
  const escaped = selector.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
  const pattern = new RegExp(`(?:^|[}\\s])${escaped}\\s*\\{([^}]*)\\}`, 'm');
  const match = cleaned.match(pattern);
  return match ? match[1] : null;
}

function getMediaBlockBody(css: string, maxWidthPx: number): string | null {
  const cleaned = stripCssComments(css);
  const header = `@media (max-width: ${maxWidthPx}px)`;
  const start = cleaned.indexOf(header);
  if (start === -1) return null;
  const openBrace = cleaned.indexOf('{', start + header.length);
  if (openBrace === -1) return null;

  let depth = 0;
  for (let i = openBrace; i < cleaned.length; i += 1) {
    if (cleaned[i] === '{') depth += 1;
    else if (cleaned[i] === '}') {
      depth -= 1;
      if (depth === 0) {
        return cleaned.slice(openBrace + 1, i);
      }
    }
  }
  return null;
}

describe('Responsive mobile overflow guards', () => {
  const appCss = styleFiles['../../src/styles/app.css'];

  it('loads app.css', () => {
    expect(appCss).toBeDefined();
  });

  it('uses minmax(0, 1fr) for mobile settings, repo grid, storage paths, and platform list', () => {
    const tabletBlock = getMediaBlockBody(appCss, 1023);
    expect(tabletBlock).not.toBeNull();
    expect(getCssRuleBody(tabletBlock!, '.settings-layout')).toMatch(
      /grid-template-columns\s*:\s*minmax\(0,\s*1fr\)\s*;/,
    );

    const mobileBlock = getMediaBlockBody(appCss, 767);
    expect(mobileBlock).not.toBeNull();
    expect(getCssRuleBody(mobileBlock!, '.opencode-repo-grid')).toMatch(
      /grid-template-columns\s*:\s*minmax\(0,\s*1fr\)\s*;/,
    );
    expect(getCssRuleBody(mobileBlock!, '.storage-paths')).toMatch(
      /grid-template-columns\s*:\s*minmax\(0,\s*1fr\)\s*;/,
    );

    expect(getCssRuleBody(appCss, '.opencode-platform-list')).toMatch(
      /grid-template-columns\s*:\s*minmax\(0,\s*1fr\)\s*;/,
    );
  });

  it('leaves only icons that are easy to touch in the top bar of a phone', () => {
    const phoneBlock = getMediaBlockBody(appCss, 480);
    expect(getCssRuleBody(phoneBlock!, '.mobile-topbar .app-btn > span')).toMatch(
      /display\s*:\s*none\s*;/,
    );
    const target = getCssRuleBody(appCss, '.mobile-topbar .app-btn,\n.mobile-topbar .avatar-circle');
    expect(target).toMatch(/min-width\s*:\s*44px\s*;/);
    expect(target).toMatch(/min-height\s*:\s*44px\s*;/);
  });

  it('wraps the options of a setting that do not fit', () => {
    const mobileBlock = getMediaBlockBody(appCss, 767);
    expect(
      getCssRuleBody(mobileBlock!, '.download-hero-box .segmented,\n  .setting-row .segmented'),
    ).toMatch(/flex-wrap\s*:\s*wrap\s*;/);
  });

  it('enforces min-width: 0 on .settings-panel and .opencode-platform-row and their children', () => {
    expect(getCssRuleBody(appCss, '.settings-panel')).toMatch(/min-width\s*:\s*0\s*;/);
    expect(getCssRuleBody(appCss, '.settings-panel > *')).toMatch(/min-width\s*:\s*0\s*;/);

    const platformRow = getCssRuleBody(appCss, '.opencode-platform-row');
    expect(platformRow).toMatch(/min-width\s*:\s*0\s*;/);
    expect(platformRow).toMatch(/max-width\s*:\s*100%\s*;/);

    const platformRowChild = getCssRuleBody(appCss, '.opencode-platform-row > *');
    expect(platformRowChild).toMatch(/min-width\s*:\s*0\s*;/);
    expect(platformRowChild).toMatch(/max-width\s*:\s*100%\s*;/);
  });

  it('constrains .opencode-platform-row__repo-link so long repo names truncate cleanly', () => {
    const repoLink = getCssRuleBody(appCss, '.opencode-platform-row__repo-link');
    expect(repoLink).not.toBeNull();
    expect(repoLink).toMatch(/min-width\s*:\s*0\s*;/);
    expect(repoLink).toMatch(/max-width\s*:\s*100%\s*;/);

    expect(
      getCssRuleBody(
        appCss,
        '.opencode-platform-row__repo-link > svg,\n.opencode-platform-row__repo-link .app-icon',
      ),
    ).toMatch(/flex-shrink\s*:\s*0\s*;/);
  });

  it('scrolls .mcp-code-block internally and wraps .mcp-endpoint-url anywhere', () => {
    const codeBlock = getCssRuleBody(appCss, '.mcp-code-block');
    expect(codeBlock).not.toBeNull();
    expect(codeBlock).toMatch(/overflow-x\s*:\s*auto\s*;/);
    expect(codeBlock).toMatch(/max-width\s*:\s*100%\s*;/);

    const endpointUrl = getCssRuleBody(appCss, '.mcp-endpoint-url');
    expect(endpointUrl).not.toBeNull();
    expect(endpointUrl).toMatch(/overflow-wrap\s*:\s*anywhere\s*;/);
    expect(endpointUrl).toMatch(/max-width\s*:\s*100%\s*;/);
  });

  it('guards Game Detail upstream repo links, README viewport, and build history items', () => {
    const repoLink = getCssRuleBody(appCss, '.upstream-author-header__repo-link');
    expect(repoLink).not.toBeNull();
    expect(repoLink).toMatch(/max-width\s*:\s*100%\s*;/);
    expect(repoLink).toMatch(/overflow-wrap\s*:\s*anywhere\s*;/);

    const readmeViewport = getCssRuleBody(appCss, '.upstream-readme-viewport');
    expect(readmeViewport).not.toBeNull();
    expect(readmeViewport).toMatch(/max-width\s*:\s*100%\s*;/);
    expect(readmeViewport).toMatch(/overflow-x\s*:\s*auto\s*;/);
    expect(readmeViewport).toMatch(/overflow-wrap\s*:\s*anywhere\s*;/);

    const historyChild = getCssRuleBody(appCss, '.build-history-item > *');
    expect(historyChild).not.toBeNull();
    expect(historyChild).toMatch(/min-width\s*:\s*0\s*;/);
    expect(historyChild).toMatch(/max-width\s*:\s*100%\s*;/);
  });
});
