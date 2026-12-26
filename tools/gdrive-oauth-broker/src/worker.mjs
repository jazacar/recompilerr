const DEFAULT_GOOGLE_AUTH_URL = 'https://accounts.google.com/o/oauth2/v2/auth';
const DEFAULT_GOOGLE_TOKEN_URL = 'https://oauth2.googleapis.com/token';
export const DRIVE_FILE_SCOPE = 'https://www.googleapis.com/auth/drive.file';
const STATE_TTL_SECS = 600;
const HANDOFF_TTL_SECS = 300;
const HANDOFF_PREFIX = 'rcb1.';
const DEFAULT_RATE_LIMIT_PER_MINUTE = 60;
const MAX_RATE_BUCKETS = 4096;
const CLIENT_STATE_RE = /^[A-Za-z0-9._-]{8,128}$/;

const textEncoder = new TextEncoder();
const textDecoder = new TextDecoder();

function base64UrlEncode(bytes) {
  let binary = '';
  for (let i = 0; i < bytes.length; i += 1) {
    binary += String.fromCharCode(bytes[i]);
  }
  return btoa(binary).replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/g, '');
}

function base64UrlDecode(str) {
  if (typeof str !== 'string' || !/^[A-Za-z0-9_-]+$/.test(str)) {
    throw new Error('invalid base64url encoding');
  }
  const padded = str + '='.repeat((4 - (str.length % 4)) % 4);
  const binary = atob(padded.replace(/-/g, '+').replace(/_/g, '/'));
  const bytes = new Uint8Array(binary.length);
  for (let i = 0; i < binary.length; i += 1) {
    bytes[i] = binary.charCodeAt(i);
  }
  return bytes;
}

function timingSafeEqual(a, b) {
  if (a.length !== b.length) return false;
  let diff = 0;
  for (let i = 0; i < a.length; i += 1) {
    diff |= a[i] ^ b[i];
  }
  return diff === 0;
}

async function deriveKeyMaterial(secret, purpose) {
  const input = textEncoder.encode(`${purpose}:${secret}`);
  const digest = await crypto.subtle.digest('SHA-256', input);
  return new Uint8Array(digest);
}

async function getSigningKey(secret) {
  const raw = await deriveKeyMaterial(secret, 'recompilerr-broker-state-hmac-v1');
  return crypto.subtle.importKey('raw', raw, { name: 'HMAC', hash: 'SHA-256' }, false, [
    'sign',
    'verify',
  ]);
}

async function getSealingKey(secret) {
  const raw = await deriveKeyMaterial(secret, 'recompilerr-broker-handoff-aes-v1');
  return crypto.subtle.importKey('raw', raw, { name: 'AES-GCM' }, false, ['encrypt', 'decrypt']);
}

export async function signBrokerState(payload, secret) {
  const body = base64UrlEncode(textEncoder.encode(JSON.stringify(payload)));
  const key = await getSigningKey(secret);
  const sig = new Uint8Array(await crypto.subtle.sign('HMAC', key, textEncoder.encode(body)));
  return `${body}.${base64UrlEncode(sig)}`;
}

export async function verifyBrokerState(token, secret, nowSec = Math.floor(Date.now() / 1000)) {
  if (typeof token !== 'string') {
    throw new Error('missing state');
  }
  const parts = token.split('.');
  if (parts.length !== 2) {
    throw new Error('malformed state');
  }
  const [body, sigB64] = parts;
  const key = await getSigningKey(secret);
  const expectedSig = new Uint8Array(
    await crypto.subtle.sign('HMAC', key, textEncoder.encode(body)),
  );
  const providedSig = base64UrlDecode(sigB64);
  if (!timingSafeEqual(expectedSig, providedSig)) {
    throw new Error('invalid state signature');
  }
  const parsed = JSON.parse(textDecoder.decode(base64UrlDecode(body)));
  if (!parsed || typeof parsed.exp !== 'number' || parsed.exp <= nowSec) {
    throw new Error('expired state');
  }
  if (typeof parsed.cs !== 'string' || !CLIENT_STATE_RE.test(parsed.cs)) {
    throw new Error('invalid client state');
  }
  return parsed;
}

export async function sealHandoffToken(payload, secret) {
  const key = await getSealingKey(secret);
  const iv = crypto.getRandomValues(new Uint8Array(12));
  const plaintext = textEncoder.encode(JSON.stringify(payload));
  const ciphertext = new Uint8Array(
    await crypto.subtle.encrypt({ name: 'AES-GCM', iv }, key, plaintext),
  );
  return `${HANDOFF_PREFIX}${base64UrlEncode(iv)}.${base64UrlEncode(ciphertext)}`;
}

export async function unsealHandoffToken(token, secret, nowSec = Math.floor(Date.now() / 1000)) {
  if (typeof token !== 'string' || !token.startsWith(HANDOFF_PREFIX)) {
    throw new Error('malformed handoff token');
  }
  const rest = token.slice(HANDOFF_PREFIX.length);
  const parts = rest.split('.');
  if (parts.length !== 2) {
    throw new Error('malformed handoff token');
  }
  const iv = base64UrlDecode(parts[0]);
  const ciphertext = base64UrlDecode(parts[1]);
  if (iv.length !== 12 || ciphertext.length < 16) {
    throw new Error('invalid handoff payload');
  }
  const key = await getSealingKey(secret);
  let plaintext;
  try {
    plaintext = await crypto.subtle.decrypt({ name: 'AES-GCM', iv }, key, ciphertext);
  } catch {
    throw new Error('invalid or tampered handoff token');
  }
  const parsed = JSON.parse(textDecoder.decode(new Uint8Array(plaintext)));
  if (!parsed || typeof parsed.exp !== 'number' || parsed.exp <= nowSec) {
    throw new Error('expired handoff token');
  }
  if (
    typeof parsed.refresh_token !== 'string' ||
    !parsed.refresh_token.trim() ||
    typeof parsed.access_token !== 'string' ||
    !parsed.access_token.trim() ||
    typeof parsed.state !== 'string' ||
    !CLIENT_STATE_RE.test(parsed.state)
  ) {
    throw new Error('incomplete handoff payload');
  }
  return parsed;
}

export function isLoopbackOrigin(origin) {
  try {
    const parsed = new URL(origin);
    return (
      parsed.hostname === 'localhost' ||
      parsed.hostname === '127.0.0.1' ||
      parsed.hostname === '[::1]'
    );
  } catch {
    return false;
  }
}

export function isAutoDeliveryOrigin(origin, allowedOriginsRaw) {
  if (!origin) return false;
  const allowedList = (allowedOriginsRaw || '')
    .split(',')
    .map((item) => item.trim())
    .filter(Boolean);
  if (allowedList.length > 0) {
    return allowedList.includes(origin);
  }
  return isLoopbackOrigin(origin);
}

export function validateReturnUrl(raw, allowedOriginsRaw) {
  if (!raw || !raw.trim()) return null;
  let parsed;
  try {
    parsed = new URL(raw.trim());
  } catch {
    throw new Error('return_url must be a valid HTTP(S) URL');
  }
  if (parsed.protocol !== 'http:' && parsed.protocol !== 'https:') {
    throw new Error('return_url must use http:// or https://');
  }
  if (parsed.username || parsed.password) {
    throw new Error('return_url must not include credentials');
  }
  const allowedList = (allowedOriginsRaw || '')
    .split(',')
    .map((item) => item.trim())
    .filter(Boolean);
  if (allowedList.length > 0 && !allowedList.includes(parsed.origin)) {
    throw new Error('return_url origin is not allowed by this broker');
  }
  // Drop any existing fragment so we control fragment delivery cleanly.
  parsed.hash = '';
  return parsed.toString();
}

function escapeHtml(text) {
  return String(text)
    .replace(/&/g, '&amp;')
    .replace(/</g, '&lt;')
    .replace(/>/g, '&gt;')
    .replace(/"/g, '&quot;')
    .replace(/'/g, '&#39;');
}

function jsonResponse(body, status = 200, extraHeaders = {}) {
  return new Response(JSON.stringify(body), {
    status,
    headers: {
      'content-type': 'application/json; charset=utf-8',
      'cache-control': 'no-store',
      'x-content-type-options': 'nosniff',
      ...extraHeaders,
    },
  });
}

function htmlResponse(html, status = 200, nonce = null) {
  const csp = nonce
    ? `default-src 'none'; style-src 'unsafe-inline'; script-src 'nonce-${nonce}'; frame-ancestors 'none'`
    : "default-src 'none'; style-src 'unsafe-inline'; frame-ancestors 'none'";
  return new Response(html, {
    status,
    headers: {
      'content-type': 'text/html; charset=utf-8',
      'cache-control': 'no-store',
      'referrer-policy': 'no-referrer',
      'x-content-type-options': 'nosniff',
      'x-frame-options': 'DENY',
      'content-security-policy': csp,
    },
  });
}

function renderMessagePage({
  title,
  description,
  handoffToken = null,
  popupPayload = null,
  confirmRedirectUrl = null,
  confirmOrigin = null,
  autoDeliverPopup = true,
}) {
  const nonce = base64UrlEncode(crypto.getRandomValues(new Uint8Array(16)));
  const escapedTitle = escapeHtml(title);
  const escapedDesc = escapeHtml(description);
  const confirmBlock =
    confirmOrigin && (confirmRedirectUrl || popupPayload)
      ? `<div class="confirm">
        <p class="warn">Confirm that you trust <strong>${escapeHtml(confirmOrigin)}</strong> to receive this Google Drive connection:</p>
        ${
          confirmRedirectUrl
            ? `<a class="btn-link" href="${escapeHtml(confirmRedirectUrl)}">Continue to ${escapeHtml(confirmOrigin)}</a>`
            : `<button id="confirm-send-btn" type="button">Send connection to ${escapeHtml(confirmOrigin)}</button>`
        }
      </div>`
      : '';
  const tokenBlock = handoffToken
    ? `<div class="box">
        <label for="code">Connection code</label>
        <textarea id="code" readonly rows="4">${escapeHtml(handoffToken)}</textarea>
        <button id="copy-btn" type="button">Copy connection code</button>
        <span id="copy-status" aria-live="polite"></span>
      </div>`
    : '';

  const script =
    popupPayload || handoffToken
      ? `<script nonce="${nonce}">
        (function () {
          var payload = ${popupPayload ? JSON.stringify(popupPayload).replace(/</g, '\\u003c') : 'null'};
          var autoDeliver = ${autoDeliverPopup ? 'true' : 'false'};
          function deliverToOpener() {
            if (payload && window.opener && typeof window.opener.postMessage === 'function') {
              try {
                window.opener.postMessage(payload.message, payload.targetOrigin);
                var status = document.getElementById('status');
                if (status) status.textContent = 'Connected. You can close this window.';
                window.setTimeout(function () { window.close(); }, 350);
                return true;
              } catch (e) {}
            }
            return false;
          }
          if (autoDeliver) {
            deliverToOpener();
          }
          var confirmBtn = document.getElementById('confirm-send-btn');
          if (confirmBtn) {
            confirmBtn.addEventListener('click', function () { deliverToOpener(); });
          }
          var copyBtn = document.getElementById('copy-btn');
          var codeEl = document.getElementById('code');
          var copyStatus = document.getElementById('copy-status');
          if (copyBtn && codeEl) {
            copyBtn.addEventListener('click', function () {
              codeEl.select();
              if (navigator.clipboard && navigator.clipboard.writeText) {
                navigator.clipboard.writeText(codeEl.value).then(function () {
                  if (copyStatus) copyStatus.textContent = 'Copied.';
                }).catch(function () {});
              }
            });
          }
        })();
      </script>`
      : '';

  const html = `<!doctype html>
<html lang="en">
<head>
  <meta charset="utf-8" />
  <meta name="viewport" content="width=device-width,initial-scale=1" />
  <title>${escapedTitle}</title>
  <style>
    body { font-family: system-ui, -apple-system, sans-serif; background: #0f172a; color: #e2e8f0; margin: 0; padding: 32px 16px; display: grid; place-items: center; min-height: 100vh; box-sizing: border-box; }
    main { max-width: 520px; width: 100%; background: #1e293b; border: 1px solid #334155; border-radius: 12px; padding: 24px; box-sizing: border-box; }
    h1 { font-size: 1.2rem; margin: 0 0 8px; }
    p { color: #94a3b8; line-height: 1.5; margin: 0 0 16px; font-size: 0.95rem; }
    .confirm { margin-bottom: 16px; padding: 12px; border: 1px solid #475569; border-radius: 8px; background: #0f172a; }
    .warn { color: #e2e8f0; margin-bottom: 10px; }
    .box { display: flex; flex-direction: column; gap: 10px; }
    label { font-size: 0.85rem; color: #cbd5e1; }
    textarea { width: 100%; box-sizing: border-box; background: #0f172a; color: #f8fafc; border: 1px solid #475569; border-radius: 8px; padding: 10px; font-family: ui-monospace, SFMono-Regular, monospace; font-size: 0.82rem; resize: none; }
    button, .btn-link { display: inline-block; align-self: flex-start; background: #6366f1; color: #fff; border: 0; border-radius: 8px; padding: 10px 16px; font-weight: 600; cursor: pointer; text-decoration: none; font-size: 0.9rem; }
    #copy-status, #status { font-size: 0.85rem; color: #4ade80; }
  </style>
</head>
<body>
  <main>
    <h1>${escapedTitle}</h1>
    <p id="status">${escapedDesc}</p>
    ${confirmBlock}
    ${tokenBlock}
  </main>
  ${script}
</body>
</html>`;

  return htmlResponse(html, 200, script ? nonce : null);
}

export function createRateLimiter(maxBuckets = MAX_RATE_BUCKETS) {
  const buckets = new Map();
  return function checkRateLimit(clientKey, limitPerMinute, nowMs = Date.now()) {
    const windowMs = 60_000;
    const cutoff = nowMs - windowMs;
    let timestamps = buckets.get(clientKey);
    if (!timestamps) {
      if (buckets.size >= maxBuckets) {
        for (const [key, list] of buckets.entries()) {
          const fresh = list.filter((ts) => ts > cutoff);
          if (fresh.length === 0) {
            buckets.delete(key);
          } else {
            buckets.set(key, fresh);
          }
          if (buckets.size < maxBuckets) break;
        }
        while (buckets.size >= maxBuckets) {
          const oldestKey = buckets.keys().next().value;
          if (oldestKey === undefined) break;
          buckets.delete(oldestKey);
        }
      }
      timestamps = [];
    } else {
      timestamps = timestamps.filter((ts) => ts > cutoff);
    }
    if (timestamps.length >= limitPerMinute) {
      buckets.set(clientKey, timestamps);
      const retryAfterSecs = Math.max(1, Math.ceil((timestamps[0] + windowMs - nowMs) / 1000));
      return { allowed: false, retryAfterSecs, bucketCount: buckets.size };
    }
    timestamps.push(nowMs);
    buckets.set(clientKey, timestamps);
    return { allowed: true, retryAfterSecs: 0, bucketCount: buckets.size };
  };
}

function readConfig(env) {
  const clientId = (env.GOOGLE_CLIENT_ID || '').trim();
  const clientSecret = (env.GOOGLE_CLIENT_SECRET || '').trim();
  const brokerSecret = (env.BROKER_SECRET || '').trim();
  if (!clientId || !clientSecret || brokerSecret.length < 16) {
    return null;
  }
  const rateLimit = Number.parseInt(String(env.RATE_LIMIT_PER_MINUTE || ''), 10);
  return {
    clientId,
    clientSecret,
    brokerSecret,
    pickerAppId: (env.GOOGLE_PICKER_APP_ID || '').trim() || null,
    pickerApiKey: (env.GOOGLE_PICKER_API_KEY || '').trim() || null,
    allowedReturnOrigins: env.ALLOWED_RETURN_ORIGINS || '',
    googleAuthUrl: (env.GOOGLE_AUTH_URL || '').trim() || DEFAULT_GOOGLE_AUTH_URL,
    googleTokenUrl: (env.GOOGLE_TOKEN_URL || '').trim() || DEFAULT_GOOGLE_TOKEN_URL,
    rateLimitPerMinute: Number.isFinite(rateLimit) && rateLimit > 0 ? rateLimit : DEFAULT_RATE_LIMIT_PER_MINUTE,
  };
}

function clientIp(request) {
  return (
    request.headers.get('cf-connecting-ip') ||
    request.headers.get('x-real-ip') ||
    request.headers.get('x-forwarded-for')?.split(',')[0]?.trim() ||
    'unknown'
  );
}

export function createBrokerHandler({ fetchImpl = fetch, nowMsFn = () => Date.now() } = {}) {
  const checkRateLimit = createRateLimiter();

  return async function handleRequest(request, env = {}) {
    const url = new URL(request.url);
    const path = url.pathname.replace(/\/+$/, '') || '/';

    if (request.method === 'GET' && path === '/health') {
      return jsonResponse({
        ok: true,
        service: 'recompilerr-gdrive-oauth-broker',
        scope: DRIVE_FILE_SCOPE,
      });
    }

    const cfg = readConfig(env);
    if (!cfg) {
      return jsonResponse(
        { error: 'OAuth broker is not properly configured on the server.' },
        500,
      );
    }

    if (request.method === 'GET' && path === '/google/picker-config') {
      return jsonResponse(
        {
          client_id: cfg.clientId,
          app_id: cfg.pickerAppId,
          api_key: cfg.pickerApiKey,
        },
        200,
        { 'cache-control': 'public, max-age=300' },
      );
    }

    if (
      (request.method === 'GET' && path === '/google/start') ||
      (request.method === 'POST' && (path === '/google/redeem' || path === '/google/refresh'))
    ) {
      const rate = checkRateLimit(`${path}:${clientIp(request)}`, cfg.rateLimitPerMinute, nowMsFn());
      if (!rate.allowed) {
        return jsonResponse(
          { error: 'Too many requests. Please try again shortly.' },
          429,
          { 'retry-after': String(rate.retryAfterSecs) },
        );
      }
    }

    if (request.method === 'GET' && path === '/google/start') {
      const clientState = (url.searchParams.get('state') || '').trim();
      if (!CLIENT_STATE_RE.test(clientState)) {
        return jsonResponse({ error: 'Missing or invalid state parameter.' }, 400);
      }

      let returnUrl = null;
      try {
        returnUrl = validateReturnUrl(url.searchParams.get('return_url'), cfg.allowedReturnOrigins);
      } catch (err) {
        return jsonResponse({ error: err.message }, 400);
      }

      const requestedMode = (url.searchParams.get('mode') || '').trim().toLowerCase();
      const mode =
        requestedMode === 'popup' || requestedMode === 'redirect' || requestedMode === 'manual'
          ? requestedMode
          : returnUrl
            ? 'popup'
            : 'manual';

      const nowSec = Math.floor(nowMsFn() / 1000);
      const signedState = await signBrokerState(
        { cs: clientState, ru: returnUrl, m: mode, exp: nowSec + STATE_TTL_SECS },
        cfg.brokerSecret,
      );

      const callbackUrl = `${url.origin}/google/callback`;
      const googleAuth = new URL(cfg.googleAuthUrl);
      googleAuth.searchParams.set('client_id', cfg.clientId);
      googleAuth.searchParams.set('redirect_uri', callbackUrl);
      googleAuth.searchParams.set('response_type', 'code');
      googleAuth.searchParams.set('scope', DRIVE_FILE_SCOPE);
      googleAuth.searchParams.set('access_type', 'offline');
      googleAuth.searchParams.set('prompt', 'consent');
      googleAuth.searchParams.set('state', signedState);

      return new Response(null, {
        status: 302,
        headers: {
          location: googleAuth.toString(),
          'cache-control': 'no-store',
          'referrer-policy': 'no-referrer',
        },
      });
    }

    if (request.method === 'GET' && path === '/google/callback') {
      const nowSec = Math.floor(nowMsFn() / 1000);
      let statePayload;
      try {
        statePayload = await verifyBrokerState(
          url.searchParams.get('state'),
          cfg.brokerSecret,
          nowSec,
        );
      } catch {
        return htmlResponse(
          '<!doctype html><title>Authorization failed</title><p>Invalid or expired authorization state. Close this window and start again from Recompilerr.</p>',
          400,
        );
      }

      const googleError = url.searchParams.get('error');
      if (googleError) {
        const targetOrigin = statePayload.ru ? new URL(statePayload.ru).origin : null;
        const canAutoDeliverError =
          statePayload.m === 'popup' &&
          targetOrigin &&
          isAutoDeliveryOrigin(targetOrigin, cfg.allowedReturnOrigins);
        return renderMessagePage({
          title: 'Google authorization cancelled',
          description: `Google declined the request (${googleError}). You can close this window and retry from Recompilerr.`,
          autoDeliverPopup: Boolean(canAutoDeliverError),
          popupPayload: canAutoDeliverError
            ? {
                targetOrigin,
                message: {
                  type: 'recompilerr:gdrive-oauth-error',
                  error: googleError,
                  state: statePayload.cs,
                },
              }
            : null,
        });
      }

      const code = (url.searchParams.get('code') || '').trim();
      if (!code) {
        return htmlResponse(
          '<!doctype html><title>Authorization failed</title><p>Missing Google authorization code.</p>',
          400,
        );
      }

      const callbackUrl = `${url.origin}/google/callback`;
      const tokenBody = new URLSearchParams({
        client_id: cfg.clientId,
        client_secret: cfg.clientSecret,
        code,
        redirect_uri: callbackUrl,
        grant_type: 'authorization_code',
      });

      const tokenResp = await fetchImpl(cfg.googleTokenUrl, {
        method: 'POST',
        headers: { 'content-type': 'application/x-www-form-urlencoded' },
        body: tokenBody.toString(),
      });
      if (!tokenResp.ok) {
        return htmlResponse(
          '<!doctype html><title>Authorization failed</title><p>Google rejected the authorization code. Close this window and try again from Recompilerr.</p>',
          400,
        );
      }

      const tokens = await tokenResp.json();
      if (!tokens?.access_token || !tokens?.refresh_token) {
        return htmlResponse(
          '<!doctype html><title>Refresh token missing</title><p>Google did not issue a refresh token. Remove Recompilerr from your Google Account third-party access list and authorize again.</p>',
          400,
        );
      }

      const handoffToken = await sealHandoffToken(
        {
          access_token: tokens.access_token,
          refresh_token: tokens.refresh_token,
          expires_in: Number(tokens.expires_in) || 3600,
          state: statePayload.cs,
          exp: nowSec + HANDOFF_TTL_SECS,
        },
        cfg.brokerSecret,
      );

      const targetOrigin = statePayload.ru ? new URL(statePayload.ru).origin : null;
      const autoDeliver = isAutoDeliveryOrigin(targetOrigin, cfg.allowedReturnOrigins);

      if (statePayload.m === 'redirect' && statePayload.ru) {
        const dest = new URL(statePayload.ru);
        const frag = new URLSearchParams({
          gdrive_handoff: handoffToken,
          gdrive_state: statePayload.cs,
        });
        dest.hash = frag.toString();
        if (autoDeliver) {
          return new Response(null, {
            status: 302,
            headers: {
              location: dest.toString(),
              'cache-control': 'no-store',
              'referrer-policy': 'no-referrer',
            },
          });
        }
        return renderMessagePage({
          title: 'Google Drive authorized',
          description:
            'Confirm your Recompilerr server origin below to finish connecting, or copy the one-time connection code manually.',
          handoffToken,
          confirmOrigin: targetOrigin,
          confirmRedirectUrl: dest.toString(),
          autoDeliverPopup: false,
        });
      }

      return renderMessagePage({
        title: 'Google Drive authorized',
        description:
          statePayload.m === 'popup' && targetOrigin
            ? autoDeliver
              ? 'Finishing connection with Recompilerr... If this window does not close automatically, copy the code below and paste it in Recompilerr.'
              : 'Confirm your Recompilerr server origin below to send the connection automatically, or copy the code manually.'
            : 'Copy the one-time connection code below and paste it into Recompilerr Settings → Storage.',
        handoffToken,
        confirmOrigin: statePayload.m === 'popup' && targetOrigin && !autoDeliver ? targetOrigin : null,
        autoDeliverPopup: autoDeliver,
        popupPayload:
          statePayload.m === 'popup' && targetOrigin
            ? {
                targetOrigin,
                message: {
                  type: 'recompilerr:gdrive-oauth-handoff',
                  handoff_token: handoffToken,
                  state: statePayload.cs,
                },
              }
            : null,
      });
    }

    if (request.method === 'POST' && path === '/google/redeem') {
      let body;
      try {
        body = await request.json();
      } catch {
        return jsonResponse({ error: 'Invalid JSON body.' }, 400);
      }
      const handoffToken = typeof body?.handoff_token === 'string' ? body.handoff_token.trim() : '';
      try {
        const unsealed = await unsealHandoffToken(
          handoffToken,
          cfg.brokerSecret,
          Math.floor(nowMsFn() / 1000),
        );
        return jsonResponse({
          access_token: unsealed.access_token,
          refresh_token: unsealed.refresh_token,
          expires_in: unsealed.expires_in,
          state: unsealed.state,
        });
      } catch (err) {
        return jsonResponse({ error: err.message }, 400);
      }
    }

    if (request.method === 'POST' && path === '/google/refresh') {
      let body;
      try {
        body = await request.json();
      } catch {
        return jsonResponse({ error: 'Invalid JSON body.' }, 400);
      }
      const refreshToken = typeof body?.refresh_token === 'string' ? body.refresh_token.trim() : '';
      if (!refreshToken) {
        return jsonResponse({ error: 'Missing refresh_token.' }, 400);
      }

      const tokenBody = new URLSearchParams({
        client_id: cfg.clientId,
        client_secret: cfg.clientSecret,
        refresh_token: refreshToken,
        grant_type: 'refresh_token',
      });
      const tokenResp = await fetchImpl(cfg.googleTokenUrl, {
        method: 'POST',
        headers: { 'content-type': 'application/x-www-form-urlencoded' },
        body: tokenBody.toString(),
      });
      if (!tokenResp.ok) {
        const status = tokenResp.status === 400 || tokenResp.status === 401 ? 401 : 502;
        return jsonResponse({ error: 'Google rejected the token refresh.' }, status);
      }
      const parsed = await tokenResp.json();
      if (!parsed?.access_token) {
        return jsonResponse({ error: 'Invalid token response from Google.' }, 502);
      }
      const out = {
        access_token: parsed.access_token,
        expires_in: Number(parsed.expires_in) || 3600,
      };
      if (typeof parsed.refresh_token === 'string' && parsed.refresh_token.trim()) {
        out.refresh_token = parsed.refresh_token.trim();
      }
      return jsonResponse(out);
    }

    return jsonResponse({ error: 'Not found.' }, 404);
  };
}

export default {
  fetch: createBrokerHandler(),
};
