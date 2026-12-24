# AGENTS.md — Recompilerr Monorepo

This repository contains the **Recompilerr** ecosystem as a monorepo. Backend and frontend stay fully decoupled through a REST contract (`/api/v1/*`) + SSE:

- **`recompilerr-server/`** — Rust backend (Axum + SQLx SQLite + OpenCode CLI + Google Drive AES-256 + Windows/Linux/Steam Deck builds). Read [`recompilerr-server/AGENTS.md`](recompilerr-server/AGENTS.md) before changing Rust code.
- **`recompilerr-web/`** — Web frontend in React 19 + TypeScript + Vite. Read [`recompilerr-web/AGENTS.md`](recompilerr-web/AGENTS.md) before changing web code.

## Global monorepo rules

1. **Strict decoupling**: `recompilerr-web` only talks to `recompilerr-server` over HTTP/SSE (`/api/v1/*`). Never import code or types directly across packages.
2. **Independent versions**: each package keeps its own `VERSION` (`x.x.x`) and `CHANGELOG.md`, using the `[x.x.x]` format and `> ...` lines.
3. **English only**: write code, comments, logs, API messages, documentation, commits and pull requests in English. The only exception is the translated UI text in `recompilerr-web/src/i18n/`.
4. **Mandatory verification before pushing**:
   - Backend: `cd recompilerr-server && cargo clippy --all-targets -- -D warnings && cargo test`
   - Frontend: `cd recompilerr-web && npm run typecheck && npm test && npm run build`
5. **CI and GHCR**:
   - `.github/workflows/ci-server.yml` and `ci-web.yml` verify each package on pushes and PRs to `main`. On PRs they always report a result, but only run the full checks when their package changes.
   - `.github/workflows/release-server.yml` publishes `ghcr.io/jazacar/recompilerr/server` on `server-v*.*.*` and `v*.*.*` tags or `workflow_dispatch`.
   - `.github/workflows/release-web.yml` publishes `ghcr.io/jazacar/recompilerr/web` on `web-v*.*.*` and `v*.*.*` tags or `workflow_dispatch`.
