import { afterEach, describe, expect, it, vi } from 'vitest';
import { PasswordGenerator } from '../../src/util/PasswordGenerator';

/** Makes crypto.getRandomValues return the given bytes in order. */
function feedRandomBytes(bytes: number[]) {
  let offset = 0;
  return vi.spyOn(crypto, 'getRandomValues').mockImplementation((array) => {
    const target = array as unknown as Uint8Array;
    for (let i = 0; i < target.length; i += 1) {
      target[i] = bytes[offset % bytes.length];
      offset += 1;
    }
    return array;
  });
}

describe('PasswordGenerator', () => {
  afterEach(() => {
    vi.restoreAllMocks();
  });

  it('returns passwords of the requested length using only the charset', () => {
    expect(PasswordGenerator.generate()).toHaveLength(14);
    const password = PasswordGenerator.generate(500);
    expect(password).toHaveLength(500);
    expect([...password].every((c) => PasswordGenerator.CHARSET.includes(c))).toBe(true);
  });

  it('uses crypto.getRandomValues and never Math.random', () => {
    const secure = vi.spyOn(crypto, 'getRandomValues');
    const insecure = vi.spyOn(Math, 'random');
    expect(PasswordGenerator.generate()).not.toBe(PasswordGenerator.generate());
    expect(secure).toHaveBeenCalled();
    expect(insecure).not.toHaveBeenCalled();
  });

  it('maps every accepted byte uniformly and discards the ones that would add bias', () => {
    const size = PasswordGenerator.CHARSET.length;
    const accepted = 256 - (256 % size);
    feedRandomBytes(Array.from({ length: 256 }, (_, i) => 255 - i));

    const counts = new Map<string, number>();
    for (const c of PasswordGenerator.generate(accepted)) {
      counts.set(c, (counts.get(c) ?? 0) + 1);
    }

    // Each character appears exactly the same number of times over one full byte cycle.
    expect(counts.size).toBe(size);
    expect(new Set(counts.values())).toEqual(new Set([accepted / size]));
  });
});
