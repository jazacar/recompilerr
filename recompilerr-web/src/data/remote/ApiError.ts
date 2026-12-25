/** An error of the API. The text is in English; `code` identifies it and `params` has its values. */
export class ApiError extends Error {
  readonly status: number;
  readonly code?: string;
  /** Seconds to wait before trying again, from the `Retry-After` header. */
  readonly retryAfterSeconds?: number;
  readonly params: Record<string, string | number>;

  constructor(
    status: number,
    message: string,
    code?: string,
    retryAfterSeconds?: number,
    params: Record<string, string | number> = {},
  ) {
    super(message);
    this.name = 'ApiError';
    this.status = status;
    this.code = code;
    this.retryAfterSeconds = retryAfterSeconds;
    this.params = params;
  }
}
