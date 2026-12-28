import type { LanguageCode } from '../data/model/LanguageCode';

export const FormatHelper = {
  formatBytes(bytes?: number | null): string {
    if (!bytes || bytes <= 0) return '0 B';
    const units = ['B', 'KB', 'MB', 'GB', 'TB'];
    let value = bytes;
    let idx = 0;
    while (value >= 1024 && idx < units.length - 1) {
      value /= 1024;
      idx += 1;
    }
    const decimals = idx >= 3 ? 2 : idx === 2 ? 1 : 0;
    return `${value.toFixed(decimals)} ${units[idx]}`;
  },

  formatGb(bytes?: number | null): string {
    if (!bytes || bytes <= 0) return '0.0 GB';
    return `${(bytes / 1024 ** 3).toFixed(1)} GB`;
  },

  formatSpeed(bytesPerSec: number): string {
    if (!bytesPerSec || bytesPerSec <= 0) return '0 MB/s';
    const mb = bytesPerSec / (1024 * 1024);
    if (mb >= 1) return `${mb.toFixed(1)} MB/s`;
    return `${Math.round(bytesPerSec / 1024)} KB/s`;
  },

  formatEta(seconds: number | null): string {
    if (seconds === null || !Number.isFinite(seconds) || seconds < 0) return '—';
    const rounded = Math.max(1, Math.round(seconds));
    if (rounded < 60) return `~${rounded}s`;
    const mins = Math.floor(rounded / 60);
    const rem = rounded % 60;
    if (mins < 60) return `~${mins}m ${rem}s`;
    const hrs = Math.floor(mins / 60);
    return `~${hrs}h ${mins % 60}m`;
  },

  /** Waiting time in words, rounded up so that it is never too short: "5 seconds", "2 minutes". */
  formatWait(seconds: number, lang: LanguageCode = 'en'): string {
    const inMinutes = seconds >= 60;
    return new Intl.NumberFormat(lang === 'es' ? 'es-ES' : 'en-US', {
      style: 'unit',
      unit: inMinutes ? 'minute' : 'second',
      unitDisplay: 'long',
    }).format(Math.ceil(inMinutes ? seconds / 60 : seconds));
  },

  computeInitials(name?: string | null): string {
    const clean = (name || '').trim();
    if (!clean) return 'RC';
    const parts = clean.split(/\s+/).filter(Boolean);
    if (parts.length >= 2) {
      return `${parts[0][0]}${parts[1][0]}`.toUpperCase();
    }
    return clean.slice(0, 2).toUpperCase();
  },

  /** Time from `since` to `now`, never negative: the clocks of server and browser can differ. */
  formatElapsed(since: string, now: number): string {
    const start = new Date(since).getTime();
    if (Number.isNaN(start)) return '—';
    const seconds = Math.max(0, Math.floor((now - start) / 1000));
    const mins = Math.floor(seconds / 60);
    if (mins === 0) return `${seconds}s`;
    if (mins < 60) return `${mins}m ${seconds % 60}s`;
    return `${Math.floor(mins / 60)}h ${mins % 60}m`;
  },

  formatDateTime(iso?: string | null, lang: LanguageCode = 'en'): string {
    if (!iso) return '—';
    const parsed = new Date(iso);
    if (Number.isNaN(parsed.getTime())) return iso;
    const locale = lang === 'es' ? 'es-ES' : 'en-US';
    return new Intl.DateTimeFormat(locale, {
      day: '2-digit',
      month: 'short',
      year: 'numeric',
    }).format(parsed);
  },

  /** With the time, for something that is near. */
  formatDayAndTime(iso: string, lang: LanguageCode = 'en'): string {
    const locale = lang === 'es' ? 'es-ES' : 'en-US';
    return new Intl.DateTimeFormat(locale, { dateStyle: 'medium', timeStyle: 'short' }).format(
      new Date(iso),
    );
  },

  formatCompactNumber(value: number, lang: LanguageCode = 'en'): string {
    if (!Number.isFinite(value) || value <= 0) return '0';
    const locale = lang === 'es' ? 'es-ES' : 'en-US';
    return new Intl.NumberFormat(locale, {
      notation: value >= 10_000 ? 'compact' : 'standard',
      maximumFractionDigits: 1,
    }).format(value);
  },

  formatCurrencyUsd(amount: number, lang: LanguageCode = 'en'): string {
    const safe = Number.isFinite(amount) && amount > 0 ? amount : 0;
    const locale = lang === 'es' ? 'es-ES' : 'en-US';
    return new Intl.NumberFormat(locale, {
      style: 'currency',
      currency: 'USD',
      minimumFractionDigits: 2,
      maximumFractionDigits: 2,
    }).format(safe);
  },

  formatResetCountdown(iso?: string | null, lang: LanguageCode = 'en'): string | null {
    if (!iso) return null;
    const locale = lang === 'es' ? 'es-ES' : 'en-US';
    const globalWithTemporal = globalThis as unknown as {
      Temporal?: {
        Now?: { zonedDateTimeISO: () => { until: (other: unknown, opts: { largestUnit: string; smallestUnit: string }) => { sign: number; days: number; hours: number; minutes: number; toLocaleString: (loc: string, opts: { style: string }) => string } } };
        Instant?: { from: (s: string) => { toZonedDateTimeISO: (tz: string) => unknown } };
      };
    };

    try {
      if (globalWithTemporal.Temporal?.Now && globalWithTemporal.Temporal?.Instant) {
        const tz = Intl.DateTimeFormat().resolvedOptions().timeZone || 'UTC';
        const now = globalWithTemporal.Temporal.Now.zonedDateTimeISO();
        const target = globalWithTemporal.Temporal.Instant.from(iso).toZonedDateTimeISO(tz);
        const diff = now.until(target, { largestUnit: 'day', smallestUnit: 'minute' });
        if (diff.sign <= 0) return null;
        return diff.toLocaleString(locale, { style: 'short' });
      }
    } catch {
      // Fall through to Intl.DurationFormat / compact breakdown below
    }

    const parsed = new Date(iso);
    if (Number.isNaN(parsed.getTime())) return null;
    const diffMs = parsed.getTime() - Date.now();
    if (diffMs <= 0) return null;

    const totalMinutes = Math.max(1, Math.round(diffMs / 60_000));
    const days = Math.floor(totalMinutes / 1440);
    const hours = Math.floor((totalMinutes % 1440) / 60);
    const minutes = totalMinutes % 60;

    const intlWithDuration = Intl as unknown as {
      DurationFormat?: new (
        loc: string,
        opts: { style: string },
      ) => { format: (d: { days?: number; hours?: number; minutes?: number }) => string };
    };
    if (typeof intlWithDuration.DurationFormat === 'function') {
      const dur = days > 0 ? { days, hours } : hours > 0 ? { hours, minutes } : { minutes };
      return new intlWithDuration.DurationFormat(locale, { style: 'short' }).format(dur);
    }

    if (days > 0) return `${days}d ${hours}h`;
    if (hours > 0) return `${hours}h ${minutes}m`;
    return `${minutes}m`;
  },

  toDayPercent(hhmm: string): number {
    const [h, m] = (hhmm || '00:00').split(':').map((n) => Number(n) || 0);
    return Math.max(0, Math.min(100, ((h * 60 + m) / 1440) * 100));
  },

  resolveApiUrl(path?: string | null): string | null {
    if (!path) return null;
    if (/^https?:\/\//i.test(path) || path.startsWith('data:') || path.startsWith('blob:')) {
      return path;
    }
    const base = (import.meta.env.VITE_API_BASE_URL || '').replace(/\/+$/, '');
    if (path.startsWith('/api/')) {
      return `${base}${path}`;
    }
    return path;
  },
};
