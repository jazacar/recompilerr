# AGENTS.md — Recompilerr Monorepo

Este repositorio contiene el ecosistema **Recompilerr** en formato monorepo manteniendo backend y frontend completamente desacoplados por contrato REST (`/api/v1/*`) + SSE:

- **`recompilerr-server/`** — Backend en Rust (Axum + SQLx SQLite + OpenCode CLI + Google Drive AES-256 + Windows/Linux/Steam Deck builds). Lee [`recompilerr-server/AGENTS.md`](recompilerr-server/AGENTS.md) antes de modificar código Rust.
- **`recompilerr-web/`** — Frontend web en React 19 + TypeScript + Vite. Lee [`recompilerr-web/AGENTS.md`](recompilerr-web/AGENTS.md) antes de modificar código web.

## Reglas globales del monorepo

1. **Desacoplamiento estricto**: `recompilerr-web` solo se comunica con `recompilerr-server` a través de HTTP/SSE (`/api/v1/*`). Nunca importes código ni tipos directamente entre paquetes.
2. **Versiones independientes**: cada subproyecto mantiene su propio `VERSION` (`x.x.x`) y `CHANGELOG.md` con formato `[x.x.x]` y líneas `> ...`.
3. **Verificación obligatoria antes de push**:
   - Backend: `cd recompilerr-server && cargo clippy --all-targets -- -D warnings && cargo test`
   - Frontend: `cd recompilerr-web && npm run typecheck && npm test && npm run build`
4. **CI y GHCR**:
   - `.github/workflows/ci-server.yml` y `ci-web.yml` verifican cada paquete en pushes/PRs a `main` filtrando por carpeta.
   - `.github/workflows/release-server.yml` publica `ghcr.io/jazacar/recompilerr/server` en tags `server-v*.*.*`, `v*.*.*` o `workflow_dispatch`.
   - `.github/workflows/release-web.yml` publica `ghcr.io/jazacar/recompilerr/web` en tags `web-v*.*.*`, `v*.*.*` o `workflow_dispatch`.
