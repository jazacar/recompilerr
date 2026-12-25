/** The request got no answer: the server or the connection is down. */
export class NetworkError extends Error {
  constructor(cause: unknown) {
    super(`network failure: ${String(cause)}`, { cause });
    this.name = 'NetworkError';
  }
}
