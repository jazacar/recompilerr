import { afterEach, describe, expect, it, vi } from 'vitest';
import { AppLogger } from '../../src/util/AppLogger';

describe('AppLogger', () => {
  afterEach(() => {
    vi.restoreAllMocks();
  });

  it('keeps dynamic values out of the console format string', () => {
    const errorSpy = vi.spyOn(console, 'error').mockImplementation(() => undefined);
    const warnSpy = vi.spyOn(console, 'warn').mockImplementation(() => undefined);
    const err = new Error('boom');

    AppLogger.error('Tag%s', 'failed %o', err);
    AppLogger.error('Tag', 'without error');
    AppLogger.warn('Tag', '100%c');

    expect(errorSpy).toHaveBeenNthCalledWith(1, '[ERROR]', '[Tag%s]', 'failed %o', err);
    expect(errorSpy).toHaveBeenNthCalledWith(2, '[ERROR]', '[Tag]', 'without error');
    expect(warnSpy).toHaveBeenCalledWith('[WARN]', '[Tag]', '100%c');
  });
});
