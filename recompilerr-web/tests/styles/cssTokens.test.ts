import { describe, expect, it } from 'vitest';

const styleFiles = import.meta.glob<string>('../../src/styles/*.css', {
  query: '?raw',
  import: 'default',
  eager: true,
});

const sourceFiles = import.meta.glob<string>('../../src/**/*.{ts,tsx}', {
  query: '?raw',
  import: 'default',
  eager: true,
});

// Optional input custom properties consumed by od-layout.css primitives with built-in fallbacks
const OD_LAYOUT_INPUT_PROPS = new Set(['--od-cols', '--od-ratio']);

function stripCssComments(css: string): string {
  return css.replace(/\/\*[\s\S]*?\*\//g, '');
}

function extractCssDeclaredProps(css: string): Set<string> {
  const declared = new Set<string>();
  const cleaned = stripCssComments(css);
  // Match custom property declarations at start of a block/declaration (not BEM modifiers like .btn--primary:hover)
  for (const match of cleaned.matchAll(/(?:^|[;{\s])(--[a-zA-Z0-9-]+)\s*:/gm)) {
    declared.add(match[1]);
  }
  return declared;
}

function extractTsDeclaredProps(source: string): Set<string> {
  const declared = new Set<string>();
  // Match quoted CSS custom property keys inside inline style objects (e.g. '--od-icon-size': size)
  for (const match of source.matchAll(/['"](--[a-zA-Z0-9-]+)['"]\s*:/g)) {
    declared.add(match[1]);
  }
  return declared;
}

function extractVarReferences(content: string): string[] {
  const refs: string[] = [];
  for (const match of content.matchAll(/var\(\s*(--[a-zA-Z0-9-]+)/g)) {
    refs.push(match[1]);
  }
  return refs;
}

function getCssRuleBody(css: string, selector: string): string | null {
  const cleaned = stripCssComments(css);
  const escaped = selector.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
  const pattern = new RegExp(`(?:^|[}\\s])${escaped}\\s*\\{([^}]*)\\}`, 'm');
  const match = cleaned.match(pattern);
  return match ? match[1] : null;
}

describe('CSS tokens and layout regression guards', () => {
  it('has zero undefined CSS custom properties across src/styles and src/**/*.{ts,tsx}', () => {
    const cssEntries = Object.entries(styleFiles);
    const codeEntries = Object.entries(sourceFiles);

    expect(cssEntries.length).toBeGreaterThan(0);
    expect(codeEntries.length).toBeGreaterThan(0);

    const declaredProps = new Set<string>(OD_LAYOUT_INPUT_PROPS);

    // Seed from tokens.css and all stylesheet declarations
    for (const [, css] of cssEntries) {
      for (const prop of extractCssDeclaredProps(css)) {
        declaredProps.add(prop);
      }
    }

    // Include inline custom properties declared in React components (e.g. --od-icon-size, --tab-accent)
    for (const [, source] of codeEntries) {
      for (const prop of extractTsDeclaredProps(source)) {
        declaredProps.add(prop);
      }
    }

    const undefinedRefs: string[] = [];

    for (const [filePath, css] of cssEntries) {
      for (const prop of extractVarReferences(stripCssComments(css))) {
        if (!declaredProps.has(prop)) {
          undefinedRefs.push(`${filePath}: ${prop}`);
        }
      }
    }

    for (const [filePath, source] of codeEntries) {
      for (const prop of extractVarReferences(source)) {
        if (!declaredProps.has(prop)) {
          undefinedRefs.push(`${filePath}: ${prop}`);
        }
      }
    }

    expect(undefinedRefs).toEqual([]);
  });

  it('adds bottom spacing to .upstream-showcase', () => {
    const appCss = styleFiles['../../src/styles/app.css'];
    expect(appCss).toBeDefined();
    const rule = getCssRuleBody(appCss, '.upstream-showcase');
    expect(rule).not.toBeNull();
    expect(rule).toMatch(/margin-bottom\s*:\s*var\(--space-6\)\s*;/);
  });

  it('wraps .ai-transport-card__head and .ai-provider-card__head headers', () => {
    const appCss = styleFiles['../../src/styles/app.css'];
    expect(appCss).toBeDefined();
    const transportHead = getCssRuleBody(appCss, '.ai-transport-card__head');
    const providerHead = getCssRuleBody(appCss, '.ai-provider-card__head');

    expect(transportHead).not.toBeNull();
    expect(transportHead).toMatch(/flex-wrap\s*:\s*wrap\s*;/);

    expect(providerHead).not.toBeNull();
    expect(providerHead).toMatch(/flex-wrap\s*:\s*wrap\s*;/);
  });

  it('prevents .status-badge from shrinking narrower than its text', () => {
    const componentsCss = styleFiles['../../src/styles/components.css'];
    expect(componentsCss).toBeDefined();
    const badgeRule = getCssRuleBody(componentsCss, '.status-badge');
    expect(badgeRule).not.toBeNull();
    expect(badgeRule).toMatch(/flex-shrink\s*:\s*0\s*;/);
  });
});
