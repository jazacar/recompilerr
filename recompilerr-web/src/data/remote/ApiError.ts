export class ApiError extends Error {
  readonly status: number;
  readonly code?: string;
  /** Seconds to wait before trying again, from the `Retry-After` header. */
  readonly retryAfterSeconds?: number;

  constructor(status: number, message: string, code?: string, retryAfterSeconds?: number) {
    super(message);
    this.name = 'ApiError';
    this.status = status;
    this.code = code;
    this.retryAfterSeconds = retryAfterSeconds;
  }
}
