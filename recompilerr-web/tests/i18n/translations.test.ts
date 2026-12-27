import { describe, expect, it } from 'vitest';
import enDict from '../../src/i18n/en.json';
import esDict from '../../src/i18n/es.json';

const en: Record<string, string> = enDict;
const es: Record<string, string> = esDict;

const sourceFiles = import.meta.glob<string>('../../src/**/*.{ts,tsx}', {
  query: '?raw',
  import: 'default',
  eager: true,
});

const placeholders = (text: string): string[] =>
  [...text.matchAll(/\{\{(\w+)\}\}/g)].map((match) => match[1]).sort();

const TRANSLATION_PREFIX_RE =
  /['"]((?:common|auth_setup|auth_login|main_shell|main_library|main_game_detail|main_settings|main_upload)_[a-z0-9_]+)['"]/g;

const T_CALL_RE = /\bt\(\s*['"]([^'"]+)['"]/g;

const KEY_MAP_PROP_RE = /\b(?:labelKey|titleKey|descKey|hintKey|toastKey)\s*:\s*['"]([^'"]+)['"]/g;

describe('i18n translation dictionaries', () => {
  it('defines identical keys, non-empty values, and matching placeholders in en.json and es.json', () => {
    const enKeys = Object.keys(en).sort();
    const esKeys = Object.keys(es).sort();

    expect(esKeys).toEqual(enKeys);

    for (const key of enKeys) {
      expect(en[key].trim().length, `en.json empty value for ${key}`).toBeGreaterThan(0);
      expect(es[key].trim().length, `es.json empty value for ${key}`).toBeGreaterThan(0);
      expect(placeholders(es[key]), `placeholder mismatch for ${key}`).toEqual(
        placeholders(en[key]),
      );
    }
  });

  it('contains every literal translation key referenced in src/**/*.{ts,tsx}', () => {
    const entries = Object.entries(sourceFiles).filter(
      ([filePath]) => !filePath.endsWith('/RecompilerrTestTags.ts'),
    );
    expect(entries.length).toBeGreaterThan(0);

    const missing: string[] = [];

    for (const [filePath, content] of entries) {
      const checked = new Set<string>();
      for (const regex of [T_CALL_RE, KEY_MAP_PROP_RE, TRANSLATION_PREFIX_RE]) {
        regex.lastIndex = 0;
        for (const match of content.matchAll(regex)) {
          const key = match[1];
          // Skip dynamic prefixes like "main_settings_tab_"
          if (key.endsWith('_') || checked.has(key)) continue;
          checked.add(key);

          if (!(key in en) || !(key in es)) {
            missing.push(`${filePath}: ${key}`);
          }
        }
      }
    }

    expect(missing).toEqual([]);
  });
});
