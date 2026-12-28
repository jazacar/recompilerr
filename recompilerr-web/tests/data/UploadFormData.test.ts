import { afterEach, beforeEach, describe, expect, it } from 'vitest';
import { ApiClient } from '../../src/data/remote/ApiClient';
import { NetworkError } from '../../src/data/remote/NetworkError';
import { TokenStore } from '../../src/data/remote/TokenStore';

/** The requests that the page opened. The test gives their answers. */
class FakeXhr {
  static last: FakeXhr;
  upload: { onprogress?: (ev: { loaded: number; total: number }) => void } = {};
  headers: Record<string, string> = {};
  url = '';
  status = 0;
  responseText = '';
  onload = () => {};
  onerror = () => {};

  constructor() {
    FakeXhr.last = this;
  }
  open(method: string, url: string) {
    this.url = `${method} ${url}`;
  }
  setRequestHeader(name: string, value: string) {
    this.headers[name] = value;
  }
  getResponseHeader(name: string) {
    return name === 'content-type' ? 'application/json' : null;
  }
  send() {}
  answer(status: number, body: unknown) {
    this.status = status;
    this.responseText = JSON.stringify(body);
    this.onload();
  }
}

describe('ApiClient.uploadFormData', () => {
  const realXhr = globalThis.XMLHttpRequest;
  let client: ApiClient;
  let progress: number[][];
  const upload = () =>
    client.uploadFormData('/file', new FormData(), (...sent) => progress.push(sent));

  beforeEach(() => {
    globalThis.XMLHttpRequest = FakeXhr as unknown as typeof XMLHttpRequest;
    client = new ApiClient(new TokenStore());
    client.setToken('sample-token');
    progress = [];
  });

  afterEach(() => {
    client.clearToken();
    globalThis.XMLHttpRequest = realXhr;
  });

  it('sends the session and tells how much was sent', async () => {
    const request = upload();
    FakeXhr.last.upload.onprogress?.({ loaded: 5, total: 10 });
    FakeXhr.last.answer(200, { ok: true });
    expect(await request).toEqual({ ok: true });
    expect(progress).toEqual([[5, 10]]);
    expect(FakeXhr.last.url).toBe('POST /file');
    expect(FakeXhr.last.headers.Authorization).toBe('Bearer sample-token');
  });

  it('counts as a request in flight until it ends, well or not', async () => {
    const saved = upload();
    expect(client.activity.isActive()).toBe(true);
    FakeXhr.last.answer(200, {});
    await saved;
    expect(client.activity.isActive()).toBe(false);

    const cut = upload();
    expect(client.activity.isActive()).toBe(true);
    FakeXhr.last.onerror();
    await expect(cut).rejects.toBeInstanceOf(NetworkError);
    expect(client.activity.isActive()).toBe(false);
  });

  it('gives the errors of the API and of the network like the other requests', async () => {
    const refused = upload();
    FakeXhr.last.answer(400, { error: 'x', code: 'firmware_invalid' });
    await expect(refused).rejects.toMatchObject({ status: 400, code: 'firmware_invalid' });

    const cut = upload();
    FakeXhr.last.onerror();
    await expect(cut).rejects.toBeInstanceOf(NetworkError);

    let ended = false;
    client.onUnauthorized(() => (ended = true));
    const expired = upload();
    FakeXhr.last.answer(401, { error: 'x', code: 'session_invalid' });
    await expect(expired).rejects.toMatchObject({ status: 401 });
    expect(ended).toBe(true);
  });
});
