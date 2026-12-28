# Security Policy

## Supported Versions

Only the latest release tags (`server-v*` and `web-v*`) on the `main` branch receive security fixes.

## Security Design Highlights

- **Passwords & Auth**: Argon2id password hashing, signed JWT authentication, RBAC (`ADMIN` / `USER`).
- **Login Limit**: Failed logins are limited by client address, and by address and username, with delays that double up to 15 minutes. The counters are in memory, so a restart clears them. They slow down password guessing from a few addresses, not a distributed attack. Behind a reverse proxy, set [`RECOMPILERR_TRUSTED_PROXIES`](README.md#login-limit-and-client-addresses).
- **Cloud Storage Encryption**: All `.zip` archives uploaded to or stored on cloud providers use streaming **WinZip AES-256** encryption protected by the administrator's global ZIP password.
- **Secrets Storage**: API tokens (OpenCode, Claude, OpenAI, Antigravity/Gemini, OpenRouter, GitHub) and OAuth2 secrets/refresh tokens are persisted outside the serialized public settings blob and are always masked in API responses and OpenAPI schemas. They are not encrypted at rest. A secret that is removed or replaced is erased from the database files, but not from the backups made before.
- **Admin API Tokens & Built-in MCP Server (`/api/v1/mcp`)**:
  - Admin API tokens use 256 bits of cryptographic randomness (`rcp_` prefix), are revealed once on creation, and are stored in SQLite **only as SHA-256 hashes** bound to the creating `ADMIN` user.
  - Disabling, demoting to `USER`, or deleting an administrator immediately revokes and invalidates all API tokens bound to that account.
  - `/api/v1/mcp` reuses the exact same `AdminUser` authentication layer and never exposes raw secrets, tokens, or password hashes.
  - **Optional Unauthenticated Access (`api_auth_required = false`)**: Authentication is required by default (`true`). Disabling `api_auth_required` executes tokenless REST and MCP requests with full administrator privileges on behalf of the admin who toggled it off, while explicit invalid tokens still return `401` and explicit `USER` JWTs remain restricted to `USER`. Only disable this on an isolated private LAN or mesh VPN; set `RECOMPILERR_FORCE_AUTH=true` to hard-lock authentication on in shared or untrusted environments.
- **Deployment Recommendation**: Recompilerr is designed to run on a private LAN or mesh VPN (such as Nebula, Tailscale, or WireGuard) behind a reverse proxy when accessed remotely.

## AI Providers, Direct API vs. CLI Mode, and Terms of Service Compliance

Recompilerr supports **OpenCode**, **Claude (Anthropic)**, **OpenAI**, **Antigravity (Google / Gemini)**, and **OpenRouter** over both **CLI mode** (official unmodified vendor binaries) and **Direct API mode** (pay-as-you-go developer REST APIs).

> [!WARNING]
> **Never extract CLI/OAuth tokens from consumer (non-API) subscription accounts** (such as Claude Pro/Max `sk-ant-oat*` tokens from `claude setup-token` or `~/.claude/.credentials.json`, ChatGPT Plus/Pro browser cookies/OAuth tokens, or Antigravity/Gemini CLI consumer OAuth tokens) to paste them into API key fields, third-party tools, or proxies. Doing so violates provider Terms of Service and **actively triggers account suspensions and permanent bans** across Anthropic, Google, and OpenAI.

- **Direct API mode (`api`)** requires an official pay-as-you-go developer API key from the provider's developer console (Anthropic Console `sk-ant-api*`, OpenAI Platform `sk-...`, Google AI Studio `GEMINI_API_KEY`, OpenRouter `sk-or-v1-...`, or OpenCode Zen/Go) and works without any vendor CLI binary installed. Recompilerr proactively rejects known consumer OAuth token formats (`sk-ant-oat*`).
- **CLI mode (`cli`)** only invokes official, unmodified vendor CLI binaries (`opencode`, `claude`, `codex`, `agy`) in headless mode with isolated state directories. Recompilerr never reads, decrypts, or scrapes vendor CLI credential stores.
- **Isolated build worker scope**: `WorkerRunner`'s `ModelGateway` currently proxies only **OpenCode (CLI)** so provider API keys never enter untrusted build containers. Non-OpenCode providers and Direct API mode are supported for repository discovery, build failure diagnostics, and non-worker build runners (`local`/`docker`); `WorkerRunner` explicitly rejects non-OpenCode/Direct-API build jobs instead of silently forwarding keys to `opencode.ai`.
- **Shared multi-user servers & Per-User AI mode (`ai_config_mode`)**: Do not share or pool a personal consumer subscription across multiple Recompilerr users. Administrators can choose between `global` mode (default, single shared configuration; standard users cannot view/edit AI settings or trigger AI jobs) and `per_user` mode (each user manages their own personal API key, model, and isolated agent home directory under `<WORK_DIR>/.users/<user_id>/`, with zero silent fallback to the global key; scheduled checks continue using the global configuration). Personal provider keys follow the same SQLite storage model as global provider keys (`user_ai_settings.provider_keys_json`): they are masked in API responses and redacted from logs, not encrypted at rest. In `per_user` mode, `POST /api/v1/games/{id}/cancel` and full build logs (`/api/v1/games/{id}/build-logs*`) intentionally remain `ADMIN`-only: full build logs contain raw tool output, technical details, and server paths (`USER` responses stay redacted), and cancelling a build stops the entire game slot including any merged or scheduled requests. When `per_user` mode is enabled without the isolated build worker (`RECOMPILERR_WORKER_DIR`), third-party build scripts run in the server container with access to `/data` (including the SQLite database), so always run the isolated build worker and use dedicated, revocable pay-as-you-go API keys with provider-side spend limits.

## Builds Run Third-Party Code

Recompilerr clones and compiles third-party repositories. Treat their build scripts as hostile code.

### With the build worker (default `docker-compose.yml`)

Builds run in the `recompilerr-build-worker` container, away from the server:

- **No access to the server:** it does not have the `/data` volume or the Docker socket. The server never runs anything that a build writes, and checks its output before packaging it.
- **No privileges:** a user that is not root, no capabilities, `no-new-privileges`, a read-only system, and limits of memory and processes.
- **One game at a time:** a build can only open the folder of its own game. The container ends after each job and starts empty, so no process or temporary file reaches the next game. The server does not open another game until the previous container is dead.
- **No network:** the container only has a loopback interface. It reaches the internet through `recompilerr-build-proxy`, which refuses private, loopback, link-local, CGNAT and cloud metadata addresses, for IPv4 and IPv6, after resolving the name. Only ports 80 and 443 are open.
- **No tokens:** builds use the models through the server, which adds the OpenCode token and only accepts the models chosen in Settings. The GitHub token and the JWT secret never reach a build either.

If the worker is not available, jobs wait in the queue or fail. They never run in the server instead. Administrators can see `builds_isolated` and `worker_online` in `GET /api/v1/server/status`.

**Known limits:**

- A container shares the kernel of the host: an exploit of the kernel can escape from it. Use a dedicated VM if that matters to you.
- A build can read its own game, and the keys and the firmware of its console, which it can need, and it has access to the internet: it can send them anywhere.
- The proxy cannot recognize your own public addresses. Services of your network with a public IPv6 address, or that your router publishes, can be reached like any other site of the internet.
- A malicious build can spend the quota of the OpenCode account while it runs. Use a dedicated token with a limit.
- `/worker` has no quota per game. The server deletes idle build caches when the disk is almost full, and stops a build if that is not enough. It checks every few seconds, so a build that writes very fast can still fill it.
- The cache of a game is kept for its next build. If a version of a project is malicious, its cache can affect later builds of that same game. Delete the game to remove it, or set `build_cache_mode` to `minimal`, which deletes the cache after each build.
- The packages contain programs made by third parties. Isolation protects the server, not the computers where you run them.

`recompilerr-server/tests/isolation/` checks this with hostile projects against the real `docker-compose.yml`, in CI.

### Without the build worker

If `RECOMPILERR_WORKER_DIR` is not set, builds are **not isolated**, and the server logs a warning when it starts. They run in the same container and as the same user (`root` in the official image).

- A malicious repository could read anything under `/data`, including the database, `jwt.secret`, stored API tokens, console keys, console firmware and game backups.
- The GitHub token and `RECOMPILERR_JWT_SECRET` are not passed to build processes as environment variables. This reduces accidental exposure but is not isolation, because both can also be stored under `/data`.
- The OpenCode token is passed to the build agent, which needs it to work. Use a dedicated token that you can revoke.
- Mounting `/var/run/docker.sock` effectively gives the server container root access to the host.

In every mode, review the selected repository before building it, use a GitHub token with minimal permissions, and run Recompilerr on a machine or VM without other sensitive data.

## Reporting a Vulnerability

Please **do not** open a public GitHub issue for security vulnerabilities.
Instead, use GitHub's **Security → Advisories → Report a vulnerability** feature on this repository so maintainers can coordinate a fix before public disclosure.
