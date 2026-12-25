import { afterEach, describe, expect, it, vi } from 'vitest';
import { copyToClipboard } from '../../src/util/copyToClipboard';

describe('copyToClipboard', () => {
  const originalClipboard = navigator.clipboard;
  const originalExecCommand = document.execCommand;

  afterEach(() => {
    Object.defineProperty(navigator, 'clipboard', {
      configurable: true,
      value: originalClipboard,
    });
    document.execCommand = originalExecCommand;
    vi.restoreAllMocks();
  });

  it('uses navigator.clipboard.writeText when available', async () => {
    const writeText = vi.fn().mockResolvedValue(undefined);
    Object.defineProperty(navigator, 'clipboard', {
      configurable: true,
      value: { writeText },
    });

    await expect(copyToClipboard('rcp_secret_123')).resolves.toBe(true);
    expect(writeText).toHaveBeenCalledWith('rcp_secret_123');
  });

  it('falls back to document.execCommand when Clipboard API is unavailable (HTTP LAN)', async () => {
    Object.defineProperty(navigator, 'clipboard', {
      configurable: true,
      value: undefined,
    });
    document.execCommand = vi.fn().mockReturnValue(true);

    await expect(copyToClipboard('rcp_secret_http')).resolves.toBe(true);
    expect(document.execCommand).toHaveBeenCalledWith('copy');
  });

  it('returns false instead of false success when neither Clipboard API nor execCommand succeeds', async () => {
    Object.defineProperty(navigator, 'clipboard', {
      configurable: true,
      value: undefined,
    });
    document.execCommand = vi.fn().mockReturnValue(false);

    await expect(copyToClipboard('rcp_secret_fail')).resolves.toBe(false);
  });
});
