import assert from 'node:assert/strict';
import { describe, it } from 'node:test';
import {
  DRIVE_FILE_SCOPE,
  createBrokerHandler,
  createRateLimiter,
  sealHandoffToken,
  signBrokerState,
  unsealHandoffToken,
  validateReturnUrl,
  verifyBrokerState,
} from '../src/worker.mjs';

const BASE_ENV = {
  GOOGLE_CLIENT_ID: 'official-client.apps.googleusercontent.com',
  GOOGLE_CLIENT_SECRET: 'GOCSPX-official-secret',
  BROKER_SECRET: '0123456789abcdef0123456789abcdef',
  GOOGLE_PICKER_APP_ID: '123456789012',
  GOOGLE_PICKER_API_KEY: 'AIzaSyFakePickerKey',
};

describe('gdrive-oauth-broker crypto & validation helpers', () => {
  it('signs and verifies broker state and rejects tampering or expiry', async () => {
    const signed = await signBrokerState(
      { cs: 'rc-abcdef123456', ru: 'http://localhost:5173/settings/storage', m: 'popup', exp: 2000 },
      BASE_ENV.BROKER_SECRET,
    );
    const verified = await verifyBrokerState(signed, BASE_ENV.BROKER_SECRET, 1500);
    assert.equal(verified.cs, 'rc-abcdef123456');

    await assert.rejects(() => verifyBrokerState(`${signed}x`, BASE_ENV.BROKER_SECRET, 1500));
    await assert.rejects(() => verifyBrokerState(signed, BASE_ENV.BROKER_SECRET, 2000));
  });

  it('seals and unseals AES-256-GCM handoff tokens and hides raw refresh tokens', async () => {
    const payload = {
      access_token: 'ya29.secret-access',
      refresh_token: '1//0g-secret-refresh',
      expires_in: 3600,
      state: 'rc-abcdef123456',
      exp: 5000,
    };
    const sealed = await sealHandoffToken(payload, BASE_ENV.BROKER_SECRET);
    assert.ok(sealed.startsWith('rcb1.'));
    assert.equal(sealed.includes('1//0g-secret-refresh'), false);
    assert.equal(sealed.includes('ya29.secret-access'), false);

    const unsealed = await unsealHandoffToken(sealed, BASE_ENV.BROKER_SECRET, 4900);
    assert.equal(unsealed.refresh_token, '1//0g-secret-refresh');
    assert.equal(unsealed.state, 'rc-abcdef123456');

    await assert.rejects(() => unsealHandoffToken(sealed, BASE_ENV.BROKER_SECRET, 5000));
    await assert.rejects(() => unsealHandoffToken(`${sealed.slice(0, -1)}A`, BASE_ENV.BROKER_SECRET, 4900));
  });

  it('rejects unsafe return URLs and honors ALLOWED_RETURN_ORIGINS', () => {
    assert.equal(validateReturnUrl('', ''), null);
    assert.equal(
      validateReturnUrl('https://recompilerr.example.com/settings/storage#old', ''),
      'https://recompilerr.example.com/settings/storage',
    );
    assert.throws(() => validateReturnUrl('javascript:alert(1)', ''));
    assert.throws(() => validateReturnUrl('https://user:pass@example.com/cb', ''));
    assert.throws(() =>
      validateReturnUrl('https://evil.example.com/cb', 'https://good.example.com'),
    );
  });
});

describe('gdrive-oauth-broker HTTP flow', () => {
  it('completes start -> callback (popup) -> redeem -> refresh end to end', async () => {
    let nowMs = 1_700_000_000_000;
    const googleCalls = [];
    const handler = createBrokerHandler({
      nowMsFn: () => nowMs,
      fetchImpl: async (url, init) => {
        const body = new URLSearchParams(String(init.body));
        googleCalls.push({ url: String(url), grant_type: body.get('grant_type'), body });
        if (body.get('grant_type') === 'authorization_code') {
          return new Response(
            JSON.stringify({
              access_token: 'ya29.initial-access',
              refresh_token: '1//0g-initial-refresh',
              expires_in: 3600,
            }),
            { status: 200, headers: { 'content-type': 'application/json' } },
          );
        }
        return new Response(
          JSON.stringify({
            access_token: 'ya29.refreshed-access',
            expires_in: 3599,
          }),
          { status: 200, headers: { 'content-type': 'application/json' } },
        );
      },
    });

    // 1. Health & picker-config
    const health = await handler(new Request('https://broker.example.com/health'), BASE_ENV);
    assert.equal(health.status, 200);
    assert.equal((await health.json()).scope, DRIVE_FILE_SCOPE);

    const picker = await handler(
      new Request('https://broker.example.com/google/picker-config'),
      BASE_ENV,
    );
    assert.deepEqual(await picker.json(), {
      client_id: BASE_ENV.GOOGLE_CLIENT_ID,
      app_id: BASE_ENV.GOOGLE_PICKER_APP_ID,
      api_key: BASE_ENV.GOOGLE_PICKER_API_KEY,
    });

    // 2. /google/start redirects to Google with drive.file scope
    const startResp = await handler(
      new Request(
        'https://broker.example.com/google/start?state=rc-1234567890&mode=popup&return_url=http%3A%2F%2Flocalhost%3A5173%2Fsettings%2Fstorage',
      ),
      BASE_ENV,
    );
    assert.equal(startResp.status, 302);
    const googleUrl = new URL(startResp.headers.get('location'));
    assert.equal(googleUrl.searchParams.get('scope'), DRIVE_FILE_SCOPE);
    assert.equal(googleUrl.searchParams.get('redirect_uri'), 'https://broker.example.com/google/callback');
    const signedState = googleUrl.searchParams.get('state');

    // 3. /google/callback returns popup HTML containing sealed handoff token (never raw refresh token)
    const cbResp = await handler(
      new Request(
        `https://broker.example.com/google/callback?code=google-auth-code&state=${encodeURIComponent(signedState)}`,
      ),
      BASE_ENV,
    );
    assert.equal(cbResp.status, 200);
    assert.equal(cbResp.headers.get('cache-control'), 'no-store');
    const html = await cbResp.text();
    assert.equal(html.includes('1//0g-initial-refresh'), false);
    const tokenMatch = html.match(/rcb1\.[A-Za-z0-9_-]+\.[A-Za-z0-9_-]+/);
    assert.ok(tokenMatch, 'expected sealed handoff token in callback page');
    const handoffToken = tokenMatch[0];

    // 4. /google/redeem unseals tokens for Recompilerr backend
    const redeemResp = await handler(
      new Request('https://broker.example.com/google/redeem', {
        method: 'POST',
        headers: { 'content-type': 'application/json' },
        body: JSON.stringify({ handoff_token: handoffToken }),
      }),
      BASE_ENV,
    );
    assert.equal(redeemResp.status, 200);
    assert.deepEqual(await redeemResp.json(), {
      access_token: 'ya29.initial-access',
      refresh_token: '1//0g-initial-refresh',
      expires_in: 3600,
      state: 'rc-1234567890',
    });

    // 5. /google/refresh refreshes using broker's client_secret
    const refreshResp = await handler(
      new Request('https://broker.example.com/google/refresh', {
        method: 'POST',
        headers: { 'content-type': 'application/json' },
        body: JSON.stringify({ refresh_token: '1//0g-initial-refresh' }),
      }),
      BASE_ENV,
    );
    assert.equal(refreshResp.status, 200);
    assert.deepEqual(await refreshResp.json(), {
      access_token: 'ya29.refreshed-access',
      expires_in: 3599,
    });
    assert.equal(googleCalls[1].body.get('client_secret'), BASE_ENV.GOOGLE_CLIENT_SECRET);
  });

  it('delivers handoff token in URL fragment in redirect mode and enforces rate limiting', async () => {
    let nowMs = 1_700_000_000_000;
    const handler = createBrokerHandler({
      nowMsFn: () => nowMs,
      fetchImpl: async () =>
        new Response(
          JSON.stringify({
            access_token: 'ya29.redir-access',
            refresh_token: '1//0g-redir-refresh',
            expires_in: 3600,
          }),
          { status: 200 },
        ),
    });

    const env = {
      ...BASE_ENV,
      ALLOWED_RETURN_ORIGINS: 'https://recomp.example.com',
      RATE_LIMIT_PER_MINUTE: '2',
    };
    const start1 = await handler(
      new Request(
        'https://broker.example.com/google/start?state=rc-redirect99&mode=redirect&return_url=https%3A%2F%2Frecomp.example.com%2Fsettings%2Fstorage',
        { headers: { 'cf-connecting-ip': '203.0.113.10' } },
      ),
      env,
    );
    assert.equal(start1.status, 302);
    const signedState = new URL(start1.headers.get('location')).searchParams.get('state');

    const cb = await handler(
      new Request(
        `https://broker.example.com/google/callback?code=c1&state=${encodeURIComponent(signedState)}`,
      ),
      env,
    );
    assert.equal(cb.status, 302);
    const dest = new URL(cb.headers.get('location'));
    assert.equal(dest.origin, 'https://recomp.example.com');
    assert.equal(dest.search, '');
    const frag = new URLSearchParams(dest.hash.slice(1));
    assert.ok(frag.get('gdrive_handoff')?.startsWith('rcb1.'));
    assert.equal(frag.get('gdrive_state'), 'rc-redirect99');

    // Second request allowed, third rate-limited
    const start2 = await handler(
      new Request('https://broker.example.com/google/start?state=rc-redirect98&mode=manual', {
        headers: { 'cf-connecting-ip': '203.0.113.10' },
      }),
      env,
    );
    assert.equal(start2.status, 302);

    const start3 = await handler(
      new Request('https://broker.example.com/google/start?state=rc-redirect97&mode=manual', {
        headers: { 'cf-connecting-ip': '203.0.113.10' },
      }),
      env,
    );
    assert.equal(start3.status, 429);
    assert.ok(Number(start3.headers.get('retry-after')) >= 1);
  });

  it('requires explicit user confirmation instead of auto-redirecting to unlisted remote origins', async () => {
    let nowMs = 1_700_000_000_000;
    const handler = createBrokerHandler({
      nowMsFn: () => nowMs,
      fetchImpl: async () =>
        new Response(
          JSON.stringify({
            access_token: 'ya29.remote-access',
            refresh_token: '1//0g-remote-refresh',
            expires_in: 3600,
          }),
          { status: 200 },
        ),
    });

    const start = await handler(
      new Request(
        'https://broker.example.com/google/start?state=rc-remote123&mode=redirect&return_url=https%3A%2F%2Funlisted.example.com%2Fsettings%2Fstorage',
      ),
      BASE_ENV,
    );
    assert.equal(start.status, 302);
    const signedState = new URL(start.headers.get('location')).searchParams.get('state');

    const cb = await handler(
      new Request(
        `https://broker.example.com/google/callback?code=c2&state=${encodeURIComponent(signedState)}`,
      ),
      BASE_ENV,
    );
    // Must render explicit confirmation page instead of 302 open-redirecting
    assert.equal(cb.status, 200);
    const html = await cb.text();
    const hrefMatch = html.match(/class="btn-link"\s+href="([^"]+)"/);
    assert.ok(hrefMatch, 'expected explicit confirmation link in callback HTML');
    const confirmUrl = new URL(hrefMatch[1].replace(/&amp;/g, '&'));
    assert.equal(confirmUrl.origin, 'https://unlisted.example.com');
    assert.equal(confirmUrl.pathname, '/settings/storage');
    assert.ok(new URLSearchParams(confirmUrl.hash.slice(1)).get('gdrive_handoff')?.startsWith('rcb1.'));
    assert.equal(html.includes('1//0g-remote-refresh'), false);

    // Google error callback also refuses auto-postMessage to unlisted remote origins
    const startPopup = await handler(
      new Request(
        'https://broker.example.com/google/start?state=rc-remote456&mode=popup&return_url=https%3A%2F%2Funlisted.example.com%2Fsettings%2Fstorage',
      ),
      BASE_ENV,
    );
    const popupState = new URL(startPopup.headers.get('location')).searchParams.get('state');
    const errCb = await handler(
      new Request(
        `https://broker.example.com/google/callback?error=access_denied&state=${encodeURIComponent(popupState)}`,
      ),
      BASE_ENV,
    );
    assert.equal(errCb.status, 200);
    const errHtml = await errCb.text();
    assert.equal(errHtml.includes('recompilerr:gdrive-oauth-error'), false);
  });

  it('strictly bounds in-isolate rate limiter map size when many fresh IPs arrive', () => {
    const check = createRateLimiter(3);
    const now = 1_700_000_000_000;
    for (let i = 0; i < 10; i += 1) {
      const res = check(`ip-${i}`, 5, now);
      assert.equal(res.allowed, true);
      assert.ok(res.bucketCount <= 3);
    }
  });
});
