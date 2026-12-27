# AGENTS.md — Recompilerr Monorepo

This repository contains the **Recompilerr** ecosystem as a monorepo. Backend and frontend stay fully decoupled through a REST contract (`/api/v1/*`) + SSE:

- **`recompilerr-server/`** — Rust backend (Axum + SQLx SQLite + OpenCode CLI + Google Drive AES-256 + Windows/Linux/Steam Deck builds). Read [`recompilerr-server/AGENTS.md`](recompilerr-server/AGENTS.md) before changing Rust code.
- **`recompilerr-web/`** — Web frontend in React 19 + TypeScript + Vite. Read [`recompilerr-web/AGENTS.md`](recompilerr-web/AGENTS.md) before changing web code.

## Global monorepo rules

1. **Strict decoupling**: `recompilerr-web` only talks to `recompilerr-server` over HTTP/SSE (`/api/v1/*`). Never import code or types directly across packages.
2. **Independent versions from git tags**: `server-vX.Y.Z` and `web-vX.Y.Z` tags are the only source of versions. Never bump versions or add `CHANGELOG.md` entries in a PR; release notes live in GitHub Releases.
3. **English only**: write code, comments, logs, API messages, documentation, commits and pull requests in English. The only exception is the translated UI text in `recompilerr-web/src/i18n/`.
4. **Mandatory verification before pushing**:
   - Backend: `cd recompilerr-server && cargo clippy --all-targets -- -D warnings && cargo test`
   - Frontend: `cd recompilerr-web && npm run typecheck && npm test && npm run build`
5. **CI and GHCR**:
   - `ci-server.yml` and `ci-web.yml` verify each package on PRs to `develop` and `main`. They always report a result, but only run the full checks when their package changes (for the server, also `docker-compose.yml`). `ci-server.yml` also attacks the real `docker-compose.yml` with hostile projects (`recompilerr-server/tests/isolation/`). It also tests the OpenCode updater script (`.github/scripts/tests/`) when the script, its tests, the server `Dockerfile` or `ci-server.yml` itself change.
   - `release-server.yml` and `release-web.yml` publish `ghcr.io/jazacar/recompilerr/{server,web}`: `next` from `develop`, `X.Y.Z-rc.N` from candidate tags, and `X.Y.Z` + `latest` from stable tags on `main`.
6. **Branches**: work branches start from `develop` and PRs target `develop`. `main` only receives releases and hotfixes. See [`CONTRIBUTING.md`](CONTRIBUTING.md).
