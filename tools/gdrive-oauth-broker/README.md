# Recompilerr Google Drive OAuth Broker

A minimal, auditable, strictly **stateless** Cloudflare Worker that enables one-click **"Sign in with Google Drive"** in Recompilerr (similar to Duplicati's OAuth handler) without requiring every user to create their own Google Cloud project.

## Security & Privacy Guarantees

- **Zero storage:** no database, no KV store, no Durable Objects.
- **Zero secret logging:** never logs authorization codes, access tokens, refresh tokens, or handoff tokens.
- **Non-restricted Drive scope:** requests only `https://www.googleapis.com/auth/drive.file`, avoiding Google's paid CASA Tier 2 audit while keeping full Recompilerr folder management and per-file ROM import via Google Picker.
- **Encrypted short-lived handoff:** raw Google `refresh_token` values never appear in browser URLs, fragments, or `postMessage` payloads. The broker seals tokens into a 5-minute AES-256-GCM `rcb1.*` handoff token that Recompilerr's backend redeems directly over HTTPS; because the broker itself is strictly stateless, one-time consumption is enforced server-side in Recompilerr by validating and consuming the single-use CSRF `state` in `AppState::cloud_oauth_states`.
- **Self-hostable & optional:** operators can deploy their own instance or disable the broker completely by setting `RECOMPILERR_GDRIVE_OAUTH_BROKER_URL=""`.

## Endpoints

| Method & Path | Purpose |
| --- | --- |
| `GET /health` | Liveness check (`{ ok, service, scope }`). |
| `GET /google/picker-config` | Public non-secret Google Picker metadata (`{ client_id, app_id, api_key }`). |
| `GET /google/start` | Validates `state` and optional `return_url`/`mode`, signs broker state (HMAC-SHA256, 10 min TTL), and redirects to Google OAuth (`drive.file`). |
| `GET /google/callback` | Verifies signed state, exchanges Google `code` for tokens, seals into a 5-minute AES-256-GCM `rcb1.*` handoff token, and delivers via popup `postMessage`, fragment redirect, or manual copy page. |
| `POST /google/redeem` | Unseals a valid `rcb1.*` handoff token for Recompilerr's backend (`{ access_token, refresh_token, expires_in, state }`). |
| `POST /google/refresh` | Refreshes a Google `refresh_token` using the broker's `GOOGLE_CLIENT_ID` and `GOOGLE_CLIENT_SECRET`. |

## Setup & Deployment (Cloudflare Workers)

1. In [Google Cloud Console](https://console.cloud.google.com/), create a project and enable **Google Drive API** and **Google Picker API**.
2. Configure **Google Auth Platform** (External) with the `https://www.googleapis.com/auth/drive.file` scope.
3. Create a **Web application** OAuth 2.0 Client ID with authorized redirect URI:
   ```text
   https://<your-broker-domain>/google/callback
   ```
4. *(For Google Picker)* Create a browser **API key** restricted to **Google Picker API** and note your numeric **Project number** (`GOOGLE_PICKER_APP_ID`).
5. Deploy with Wrangler:
   ```bash
   cd tools/gdrive-oauth-broker
   wrangler secret put GOOGLE_CLIENT_ID
   wrangler secret put GOOGLE_CLIENT_SECRET
   wrangler secret put BROKER_SECRET
   # Optional for Google Picker:
   wrangler secret put GOOGLE_PICKER_APP_ID
   wrangler secret put GOOGLE_PICKER_API_KEY
   wrangler deploy
   ```
6. Complete Google's free standard OAuth app verification so users do not see the unverified app screen and refresh tokens do not expire after 7 days.
7. Point Recompilerr to your broker via:
   ```bash
   RECOMPILERR_GDRIVE_OAUTH_BROKER_URL=https://<your-broker-domain>
   ```
   For production deployments, also configure a Cloudflare WAF rate-limiting rule on `/google/*` in addition to the built-in per-isolate limiter.

## Running Tests

Requires Node.js 20+ (no external packages needed):

```bash
node --test tools/gdrive-oauth-broker/tests/worker.test.mjs
```
