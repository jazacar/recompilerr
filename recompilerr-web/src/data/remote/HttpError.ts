import { ApiError } from './ApiError';

/** An error without the JSON body of the API, for example the page of a proxy in front of it. */
export class HttpError extends ApiError {
  constructor(status: number, retryAfterSeconds?: number) {
    super(status, `HTTP ${status}`, undefined, retryAfterSeconds);
    this.name = 'HttpError';
  }
}
