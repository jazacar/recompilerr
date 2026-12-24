// Values are passed as separate arguments: the first console argument is a format string, so
// interpolating dynamic text into it would let sequences such as %s or %c alter the output.
export const AppLogger = {
  trace(tag: string, message: string): void {
    if (import.meta.env.DEV && import.meta.env.MODE !== 'test') {
      console.debug('[TRACE]', `[${tag}]`, message);
    }
  },
  debug(tag: string, message: string): void {
    if (import.meta.env.DEV && import.meta.env.MODE !== 'test') {
      console.debug('[DEBUG]', `[${tag}]`, message);
    }
  },
  info(tag: string, message: string): void {
    if (import.meta.env.MODE !== 'test') {
      console.info('[INFO]', `[${tag}]`, message);
    }
  },
  warn(tag: string, message: string): void {
    console.warn('[WARN]', `[${tag}]`, message);
  },
  error(tag: string, message: string, err?: unknown): void {
    if (err !== undefined) {
      console.error('[ERROR]', `[${tag}]`, message, err);
    } else {
      console.error('[ERROR]', `[${tag}]`, message);
    }
  },
};
