# Recompilerr

[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)
[![Server CI](https://github.com/jazacar/recompilerr/actions/workflows/ci-server.yml/badge.svg)](https://github.com/jazacar/recompilerr/actions/workflows/ci-server.yml)
[![Web CI](https://github.com/jazacar/recompilerr/actions/workflows/ci-web.yml/badge.svg)](https://github.com/jazacar/recompilerr/actions/workflows/ci-web.yml)
[![Docker GHCR](https://img.shields.io/badge/GHCR-linux%2Famd64-2496ED?logo=docker&logoColor=white)](https://github.com/orgs/jazacar/packages?repo_name=recompilerr)

**Self-hosted open-source static game recompilation orchestrator** built with **Rust (Axum + SQLite)**, **React 19 + TypeScript**, and **OpenCode AI**.

Recompilerr is a self-hosted build manager and preservation tool that automates building community open-source static recompilation projects against **your own legally dumped backups**, honoring CPU core limits and quiet hours, and producing plug-and-play portable packages for **Windows x64**, **Linux x86_64**, and **Steam Deck (Zen 2 / SteamOS)** — with optional AES-256 encrypted Google Drive integration.

---

## Legal & Preservation Notice

- **Recompilerr is strictly a 100% open-source build automation & preservation orchestrator.** It does **not** ship, host, distribute, download, or link to ROMs, copyrighted game files, firmware, or cryptographic keys for any console.
- Users are solely responsible for supplying their own legally obtained backups and keys from hardware and games they own.
- This is an independent project. It is not affiliated with, sponsored by, or endorsed by Nintendo, Valve, or Microsoft.

---

## Monorepo structure

```text
recompilerr/
├── recompilerr-server/   # Rust backend (Axum + SQLite WAL + OpenAPI 3.1 + SSE + OpenCode CLI)
├── recompilerr-web/      # Decoupled web frontend (React 19 + TypeScript + Vite + Nginx)
├── docker-compose.yml    # Production-ready deployment from GHCR
├── docker-compose.next.yml  # Pre-release environment (:next / :X.Y.Z-rc.N)
├── LICENSE               # MIT license (OSI-approved)
├── CONTRIBUTING.md       # Guide for contributors and new adapters
├── SECURITY.md           # Security policy and AES-256 encryption
└── .github/workflows/    # CI and automatic per-component publishing to ghcr.io
```

> Frontend and backend stay fully decoupled through REST `/api/v1/*` + SSE, ready for future native clients (such as `recompilerr-android/`) or new console/cloud adapters in this same monorepo.

---

## Key features

- **Discovery and builds assisted by OpenCode AI**: multi-source search for open-source recompilation repositories, live model selector (OpenCode Zen / OpenCode Go / custom), quota meter (5h, weekly, monthly) and automatic error diagnosis.
- **Real cross-platform builds**:
  - **Windows x64**: portable cross-compiled `.exe`, ready to double-click.
  - **Linux x86_64 (Portable)**: native `-O3 -march=x86-64` build, self-contained `.so` libraries (`patchelf` `$ORIGIN/lib`) and an executable (`+x`) `.sh` launcher.
  - **Steam Deck (SteamOS · Zen 2)**: optimized `-O3 -march=znver2 -mtune=znver2` / `target-cpu=znver2` build, Vulkan RADV + Gamescope 1280×800 and a `-SteamDeck.sh` launcher ready for **Add to Steam**.
- **Portable save standard (`recompilerr-saves/`)**: saves live next to the executable and are never overwritten when you extract an update on top.
- **Modular cloud storage with mandatory AES-256 encryption** (Google Drive included; extensible to Dropbox and OneDrive):
  - **Direct transfer**: import `.zip` backups from Google Drive and send portable builds straight to Drive as `.zip` files encrypted with your global password.
  - **Primary cloud storage**: use Google Drive as the main disk without keeping files on the local server (only a temporary cache during builds).
- **24/7 and multi-user control (RBAC)**: CPU core limit, quiet hours without builds, automatic online cover art, independent retention per OS, and `ADMIN` / `USER` roles.

---

## Quick deployment with Docker Compose (GHCR)

```bash
curl -O https://raw.githubusercontent.com/jazacar/recompilerr/main/docker-compose.yml
docker compose pull
docker compose up -d
```

Open `http://<server-ip>:3000` to complete the setup wizard (administrator account + OpenCode token).

### Images published to GitHub Container Registry

- Backend: `ghcr.io/jazacar/recompilerr/server:latest`
- Frontend: `ghcr.io/jazacar/recompilerr/web:latest`

| Image tag | Content |
|---|---|
| `latest`, `X.Y.Z` | Stable releases |
| `X.Y.Z-rc.N` | Release candidates |
| `next` | Latest `develop` build; may break at any time |

### Trying pre-releases

[`docker-compose.next.yml`](docker-compose.next.yml) runs next to production with its own data (`./data-next`) and port (`3001`, only reachable from the same machine by default):

```bash
curl -O https://raw.githubusercontent.com/jazacar/recompilerr/main/docker-compose.next.yml
docker compose -f docker-compose.next.yml up -d
```

Never point it at your production `data/` folder: database migrations cannot be undone.

---

## Local development

```bash
# 1. Backend (port 8080)
cd recompilerr-server
cargo clippy --all-targets -- -D warnings && cargo test
RECOMPILERR_SIMULATE_PIPELINE=true cargo run

# 2. Frontend (port 5173, proxies /api)
cd recompilerr-web
npm ci
npm run typecheck && npm test
npm run dev
```

---

## Publishing releases

A maintainer publishes a release from **GitHub → Releases** by creating a `server-vX.Y.Z` or `web-vX.Y.Z` tag. No file needs editing: the version comes from the tag. See [Releases](CONTRIBUTING.md#releases-maintainers).

You can also export offline `.tar.gz` bundles with `./recompilerr-server/export-docker.sh` and `./recompilerr-web/export-docker.sh`.

---

## Contributing and license

Contributions are welcome! See [`CONTRIBUTING.md`](CONTRIBUTING.md) to add new console adapters (`ConsoleAdapter`), cloud providers (`CloudStorageProvider`, such as Dropbox/OneDrive) or UI improvements.

Distributed under the **MIT** license — see [`LICENSE`](LICENSE).

---

## Package documentation

- Backend: [`recompilerr-server/README.md`](recompilerr-server/README.md) · [`recompilerr-server/AGENTS.md`](recompilerr-server/AGENTS.md) · [`recompilerr-server/CHANGELOG.md`](recompilerr-server/CHANGELOG.md)
- Frontend: [`recompilerr-web/README.md`](recompilerr-web/README.md) · [`recompilerr-web/AGENTS.md`](recompilerr-web/AGENTS.md) · [`recompilerr-web/CHANGELOG.md`](recompilerr-web/CHANGELOG.md)
