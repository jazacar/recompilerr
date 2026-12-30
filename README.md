<div align="center">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="recompilerr-web/public/assets/brand/logo-dark.svg" />
  <source media="(prefers-color-scheme: light)" srcset="recompilerr-web/public/assets/brand/logo-light.svg" />
  <img alt="Recompilerr — Self-hosted open-source static game recompilation orchestrator" src="recompilerr-web/public/assets/brand/logo-light.svg" width="320" />
</picture>

<h1>Self-Hosted Static Game Recompilation Orchestrator</h1>

<p>
  <strong>Automate open-source static game recompilations from your own legally dumped backups</strong> — powered by <strong>Rust (Axum + SQLite)</strong>, <strong>React 19 + TypeScript</strong>, and <strong>OpenCode AI</strong> — into ready-to-play portable packages for <strong>Windows</strong>, <strong>Linux</strong>, and <strong>Steam Deck</strong>.
</p>

<p>
  <a href="LICENSE"><img src="https://img.shields.io/badge/License-MIT-3B82F6.svg" alt="MIT License" /></a>
  <a href="https://github.com/jazacar/recompilerr/actions/workflows/ci-server.yml"><img src="https://github.com/jazacar/recompilerr/actions/workflows/ci-server.yml/badge.svg" alt="Server CI status" /></a>
  <a href="https://github.com/jazacar/recompilerr/actions/workflows/ci-web.yml"><img src="https://github.com/jazacar/recompilerr/actions/workflows/ci-web.yml/badge.svg" alt="Web CI status" /></a>
  <a href="https://github.com/orgs/jazacar/packages?repo_name=recompilerr"><img src="https://img.shields.io/badge/GHCR-linux%2Famd64-2496ED?logo=docker&logoColor=white" alt="Docker images on GitHub Container Registry" /></a>
  <a href="https://github.com/jazacar/recompilerr/tags"><img src="https://img.shields.io/github/v/tag/jazacar/recompilerr?filter=server-v*&sort=semver&label=Server&color=5B6CFF" alt="Latest Recompilerr server release tag" /></a>
  <a href="https://github.com/jazacar/recompilerr/tags"><img src="https://img.shields.io/github/v/tag/jazacar/recompilerr?filter=web-v*&sort=semver&label=Web&color=10B981" alt="Latest Recompilerr web release tag" /></a>
</p>

<p>
  <img src="https://img.shields.io/badge/Rust-Axum%20%2B%20SQLite-DEA584?logo=rust&logoColor=white" alt="Rust Axum and SQLite backend" />
  <img src="https://img.shields.io/badge/React%2019-TypeScript%20%2B%20Vite-3178C6?logo=react&logoColor=white" alt="React 19 TypeScript Vite frontend" />
  <img src="https://img.shields.io/badge/OpenCode-AI%20CLI%20v2-5B6CFF" alt="OpenCode AI CLI v2 integration" />
  <img src="https://img.shields.io/badge/Storage-Local%20%7C%20AES--256%20Cloud-10B981" alt="Local disk and AES-256 encrypted cloud storage" />
</p>

<p>
  <a href="#features">Features</a> ·
  <a href="#screenshots">Screenshots</a> ·
  <a href="#how-it-works">How It Works</a> ·
  <a href="#user-guide">User Guide</a> ·
  <a href="#docker-deployment">Docker Deployment</a> ·
  <a href="#configuration">Configuration</a> ·
  <a href="#security">Security</a> ·
  <a href="#contributing">Contributing</a>
</p>

<br />

<img src="docs/screenshots/hero-library-dark.webp" alt="Recompilerr self-hosted web interface in dark theme showing a static game recompilation library with Ready, Recompiling 68 percent, Update available, and Queued statuses alongside Windows, Linux, and Steam Deck target badges" width="100%" />

</div>

> [!IMPORTANT]
> **Legal & Preservation Notice**
>
> Recompilerr is strictly a **100% open-source build automation and game preservation orchestrator**. It does **not** ship, host, distribute, download, or link to ROMs, copyrighted game files, firmware, or console cryptographic keys.
>
> Users are solely responsible for supplying their own legally obtained backups and keys from hardware and games they own. This is an independent community project and is not affiliated with, sponsored by, or endorsed by Nintendo, Valve, or Microsoft.

---

## Features

Built for homelabs, self-hosters, and open-source game preservation enthusiasts, Recompilerr turns manual C++/Rust recompilation workflows into a hands-off, multi-user web service:

- **Multi-Provider AI Discovery & Build Intelligence** — Supports **OpenCode**, **Claude (Anthropic)**, **OpenAI**, **Antigravity (Google / Gemini)**, and **OpenRouter** via both **CLI mode** (official unmodified `opencode`, `claude`, `codex`, `agy` binaries) and **Direct API mode** (pay-as-you-go developer APIs with zero CLI binaries required). Automatically searches open-source static recompilation repositories, tracks upstream commits and releases, analyzes build recipes, diagnoses failures, and monitors **OpenCode Go** quotas and **OpenRouter** key spend. *(Note: the isolated Docker build worker's `ModelGateway` currently proxies only OpenCode CLI builds; other providers and Direct API mode work for discovery, diagnostics, and non-worker runners.)*
  - *Per-user vs. global AI policy*: Administrators can keep the server in **`global`** mode (default — single shared configuration) or switch to **`per_user`** mode so each user saves, tests, and clears their own personal AI credentials and isolated usage stats under **Settings → AI**, and can trigger project searches and recompilations on existing games using strictly their own quota (never falling back to the global key; scheduled checks always use the global configuration).
  - *Compliance notice*: Never extract OAuth/CLI tokens (e.g. `sk-ant-oat*`) from consumer subscription plans to use in API mode or third-party wrappers — doing so violates provider Terms of Service and risks account suspension or permanent bans. Always use official pay-as-you-go developer API keys for Direct API mode (see [`SECURITY.md`](SECURITY.md)).
- **Native Multi-OS Portable Builds** — Compiles real, standalone executables for **Windows x64**, **Linux x86_64**, and **Steam Deck (SteamOS · Zen 2)** from a single self-contained Docker container with preinstalled Clang, LLD, CMake, Ninja, MinGW-w64, `patchelf`, and Rust toolchains.
- **Save-Safe Portable Standard (`recompilerr-saves/`)** — Redirects saves and configuration next to the executable and always excludes `recompilerr-saves/` from generated `.zip` archives so extracting a newer build never overwrites your progress.
- **Modular AES-256 Cloud & Local Storage** — Store backups and portable builds on local disks (with multi-disk HDD/SSD/NVMe volume support), in **Google Drive** with mandatory streaming **WinZip AES-256** encryption, or in **Nextcloud and other WebDAV servers**, where that encryption is optional. One mode is active at a time, and the library only shows its games.
- **24/7 Homelab Resource Control** — Configure CPU core affinity (`taskset` + `nice`), concurrent build limits, visual **24-hour quiet-hours schedules** (pausing builds during busy household/server hours), incremental Git/CMake/Cargo build caches, and per-OS build retention.
- **Multi-User RBAC & Live SSE UI** — Separate `ADMIN` and `USER` roles, real-time Server-Sent Events (SSE) progress and terminal logs, resumable chunked multi-GB uploads, automatic online cover art, bilingual **English / Spanish** UI, and **Dark / Light / Auto** themes.

### Target Platforms

| Platform | Status | Compilation & Packaging Details |
| :--- | :---: | :--- |
| **Windows x64** | Active | Cross-compiled via `mingw-w64` & `x86_64-pc-windows-gnu`; portable `.zip` with double-click `.exe` and `recompilerr-saves/` isolation |
| **Linux x86_64** | Active | Native build with the project's own compiler flags, bundled `.so` libraries (`patchelf` `$ORIGIN/lib`) and executable `.sh` launcher |
| **Steam Deck (SteamOS · Zen 2)** | Active | The project's own Steam Deck or Linux build, tuned for Zen 2 only when compatible with its flags; Vulkan RADV + Gamescope 1280×800, `-SteamDeck.sh` launcher ready for *Add to Steam* |
| **macOS Apple Silicon** | Planned | Native ARM64 `.app` bundle targeting Metal / MoltenVK |

### Console Adapters (`ConsoleAdapter`)

| Console | Status | Notes |
| :--- | :---: | :--- |
| **Nintendo Switch (V1)** | Active | `SwitchAdapter` — `.zip` backup inspection, TitleID detection, `prod.keys` validation, automatic cover lookup |
| **Nintendo Switch 2** | Active | `Switch2Adapter` — `.zip` backup inspection, Switch 2 TitleID normalization (`0400...`), `switch2.keys` / `prod.keys` validation, automatic cover lookup |
| **Nintendo 64** | Planned | Extensible via `ConsoleAdapter` for open-source `N64Recomp` projects |
| **Xbox 360** | Planned | Extensible via `ConsoleAdapter` for open-source `XenonRecomp` projects |

### Storage Backends (`CloudStorageProvider`)

| Backend | Status | Modes & Security |
| :--- | :---: | :--- |
| **Local Disk** | Active | Single `/data` volume or split `/data/roms`, `/data/builds`, and `/data/work` mounts with live disk usage telemetry |
| **Google Drive** | Active | Cloud Storage mode for ROMs and builds, with encrypted import/export and mandatory streaming WinZip AES-256 encryption |
| **WebDAV** (Nextcloud, Apache, rclone…) | Active | Cloud Storage mode for ROMs and builds, in a folder of your own server, with optional WinZip AES-256 encryption. See [its limits and settings](recompilerr-server/README.md#webdav-storage) |
| **Dropbox** | Planned | Modular provider architecture ready in `recompilerr-server/src/engine/cloud/` |
| **OneDrive** | Planned | Modular provider architecture ready in `recompilerr-server/src/engine/cloud/` |

---

## Screenshots

> All screenshots below are captured from a clean instance populated exclusively with **100% synthetic, fictional titles** (`0100000000000001`–`0100000000000008`) and original geometric placeholder artwork.

### Game Detail, Live 6-Stage Pipeline & Build Logs

Follow every stage from archive verification to cross-platform packaging in real time over SSE, inspect OpenCode's detected improvements and build strategy, read live terminal logs, and download portable packages in one click.

<img src="docs/screenshots/game-detail-pipeline.webp" alt="Recompilerr game detail page showing a one-click multi-OS download box for Windows, Linux, and Steam Deck, OpenCode Intelligence summary, six-stage live build pipeline at 68 percent, streaming terminal logs, and build artifact history" width="100%" />

### OpenCode AI Models & Live Quota Dashboard

Switch seamlessly between **OpenCode Zen**, **OpenCode Go**, and custom CLI models while tracking real-time 5-hour, weekly, and monthly remaining quota windows alongside cumulative local server token and cost statistics.

<img src="docs/screenshots/settings-opencode-ai.webp" alt="Recompilerr AI Agent settings screen displaying OpenCode API connection, CLI model selector, live five-hour weekly and monthly quota gauges, local token usage stats, and optional GitHub Personal Access Token configuration" width="100%" />

### Performance, CPU Limits & 24-Hour Quiet Hours

Cap CPU cores allocated to compilation, define visual 24-hour blackout windows by day of week so builds never interrupt daytime workloads.

<img src="docs/screenshots/settings-performance-quiet.webp" alt="Recompilerr Performance and Scheduling settings showing the CPU core slider, concurrency pill, visual 24-hour quiet-hours blackout schedule editor" width="100%" />

### Target Operating Systems & Console Adapters

Enable any combination of **Windows**, **Linux**, and **Steam Deck** targets per server and manage console decryption keys and adapters from one unified panel.

<img src="docs/screenshots/settings-consoles-targets.webp" alt="Recompilerr Consoles and Target OS settings showing switches for Windows portable exe, Linux x86_64, and Steam Deck SteamOS Zen 2 builds alongside Nintendo Switch configured keys and planned N64 and Xbox 360 adapters" width="100%" />

### Local or Cloud Storage & AES-256 Encryption

Choose between **Local Storage** and **Cloud Storage** in **Settings → Storage**, which in local mode also shows real server disk occupancy (ROMs, portable builds, cache, dedicated build worker storage when isolated builds are enabled, non-Recompilerr usage, free space, and low-space warnings, including a separate disk view when `/worker` is mounted on its own volume). To activate the cloud, connect Google Drive via OAuth2 and set the global AES-256 ZIP password that encrypts every archive there, or connect a WebDAV server such as Nextcloud, where encryption is your choice. Changing the mode never deletes the games of the other one: they come back when you activate it again.

**Disk space is managed for you.** Before a build, an upload or an import starts, the server reserves the space that it needs. If there is not enough, it deletes the build caches that have not been used for the longest time, never the one of a game that is being built, and never ROMs, builds or covers. A build that still does not fit waits in the queue until other work ends, and its page says what it waits for. One that can never fit fails at once and says how much space is missing. **Settings → Storage** shows the space that build caches use, and sets their mode (`build_cache_mode` in the API and MCP): `automatic` (default: caches are kept while there is space) or `minimal`, which deletes the cache of a game after each build. **`minimal` also deletes every idle cache right away, and rebuilding one can take hours.**

<img src="docs/screenshots/settings-storage-cloud.webp" alt="Recompilerr Storage settings with the Local Storage and Cloud Storage mode cards, Cloud Storage active, Google Drive connected, OAuth2 configuration, AES-256 ZIP password and cloud folders" width="100%" />

### Light Theme & Responsive Mobile Experience

Designed dark-first with full semantic token parity in **Light** and **Automatic** modes, plus an ergonomic mobile layout with dedicated bottom navigation for browsing your library from a phone or handheld.

<table>
  <tr>
    <th width="72%">Light Theme (Desktop)</th>
    <th width="28%">Mobile Responsive (390px)</th>
  </tr>
  <tr>
    <td valign="top">
      <img src="docs/screenshots/library-light.webp" alt="Recompilerr web UI in Light theme showing the responsive game library grid with Ready, Recompiling, Update available, and Queued status badges" width="100%" />
    </td>
    <td valign="top">
      <img src="docs/screenshots/mobile-library-dark.webp" alt="Recompilerr mobile web interface in Dark theme showing the sticky top bar, console filter chips, two-column game cards, and bottom navigation bar" width="100%" />
    </td>
  </tr>
</table>

---

## How It Works

Recompilerr keeps its **Rust backend** (`recompilerr-server`) and **React 19 frontend** (`recompilerr-web`) completely decoupled over a versioned REST API (`/api/v1/*`), Server-Sent Events (`/api/v1/events`), and an auto-generated OpenAPI 3.1 spec (`/api/v1/openapi.json`).

```mermaid
flowchart LR
    U["User Legal .zip Backup"] -->|"Chunked Upload or Cloud Import"| API["Recompilerr Server (Rust · Axum · SQLite)"]
    API -->|"1. Inspect & Verify"| CA["ConsoleAdapter (TitleID · prod.keys)"]
    API -->|"2. Discover & Analyze"| AI["OpenCode AI CLI v2 + GitHub"]
    AI -->|"3. Recipe & Upstream Diff"| SCH["24/7 RecompScheduler (CPU Limits · Quiet Hours)"]
    CA --> SCH
    SCH -->|"4. Cross-Compile & Cache"| BLD["BuildRunner (Clang · MinGW · Rust · patchelf)"]
    BLD -->|"5. Package (Exclude recompilerr-saves/)"| PKG["Portable .zip Artifacts"]
    PKG -->|"Windows x64 (.exe)"| WIN["Windows PC"]
    PKG -->|"Linux x86_64 (.sh)"| LIN["Linux Desktop"]
    PKG -->|"Zen 2 · Gamescope (.sh)"| DECK["Steam Deck"]
    API <-->|"Local Volumes or Streaming AES-256"| STR["Storage (Local Disk / Google Drive / WebDAV)"]
    API -->|"REST + Real-Time SSE"| WEB["Recompilerr Web UI (React 19 · Nginx)"]
```

Every game moves through a transparent **6-stage pipeline**:

1. **Archive ready** — Verifies your uploaded `.zip` backup and inspects metadata via the active `ConsoleAdapter`.
2. **OpenCode search** — Queries community indexes and GitHub repositories, filtering strictly to prevent franchise false positives.
3. **Build analysis** — Evaluates upstream changes, dependencies, and portable save redirection (`./recompilerr-saves/`).
4. **Compiling** — Runs incremental cross-platform compilation inside the scheduler's CPU core and quiet-hours budget.
5. **Packaging** — Verifies real compiled binaries (never dummy stubs), bundles required Linux `.so` libraries, and streams portable `.zip` archives while excluding `recompilerr-saves/`.
6. **Ready** — Publishes 1-click multi-OS downloads to all authorized users and schedules periodic upstream update checks.

---

## User Guide

### 1. First-Run Setup Wizard

When you open `http://<server-ip>:3000` for the first time on a fresh server, Recompilerr launches a two-step guided wizard:

1. **Create the Administrator Account (`ADMIN`)** — Choose a username, display name, and strong password (hashed with Argon2id).
2. **Connect OpenCode AI** — Paste your **OpenCode Zen** or **OpenCode Go** API token (or click *Skip* and configure it later under **Settings → AI Agent & Repositories**).
3. **Configure Consoles & Targets (Optional)** — In **Settings → Consoles & Target OS**, enable the operating systems you want built (Windows, Linux, Steam Deck) and upload your own legally dumped console keys (such as `prod.keys` for Switch). A few games also need data of the console's own system: for them, upload a `.zip` with the firmware dumped from your own console, of a version that matches your keys (Settings warns you if the keys of a Switch do not open it). A build that needs it says so, and all the others work without it.
4. **Add Your First Backup** — Click **+ Add game** to upload a legal `.zip` backup via resumable chunked upload (or import one from Google Drive or WebDAV) and let Recompilerr discover and build the open-source recompilation automatically.

### 2. Roles at a Glance (`ADMIN` vs `USER`)

| Capability | `ADMIN` | `USER` |
| :--- | :---: | :---: |
| Browse game library & search by title or TitleID | Yes | Yes |
| Real-time status updates over SSE | Yes | Yes |
| One-click portable `.zip` downloads (Windows / Linux / Steam Deck) | Yes | Yes |
| Personal theme (`Dark` / `Light` / `Auto`), language (`EN` / `ES`) & password | Yes | Yes |
| Upload ROM backups, trigger searches, recompile, edit & delete games | Yes | — |
| Inspect OpenCode build strategy & live technical build terminal logs | Yes | Redacted |
| Manage OpenCode / GitHub tokens, CPU limits, quiet hours, keys, cloud & users | Yes | — |

### 3. Playing Portable Builds & Save Safety (`recompilerr-saves/`)

Every compiled package is self-contained and designed to run without installers or registry entries:

- **Windows x64** — Download the Windows `.zip`, extract it into any folder, and **double-click the `.exe`**.
- **Linux x86_64** — Download the Linux `.zip`, extract it, and run the included **`.sh` launcher** (`chmod +x` is pre-applied; required shared libraries are bundled under `lib/` via `$ORIGIN/lib`).
- **Steam Deck (SteamOS)** — Switch to **Desktop Mode**, extract the Steam Deck `.zip`, right-click the **`*-SteamDeck.sh`** launcher and select **Add to Steam**, then switch back to **Gaming Mode** to play at native 1280×800 via Vulkan RADV and Gamescope.

> [!NOTE]
> **Interrupted downloads:** press *Resume* in the browser and the download goes on from where it was, up to 12 hours after the cut and 3 days after it began. If the server restarted in between, or the time is over, the browser discards the part that it had: start the download again from the web. Builds in a cloud storage that cannot identify its files (for example a WebDAV server without ETags) always start from the beginning.

> [!TIP]
> **Upgrading Without Losing Saves (`recompilerr-saves/`)**
>
> Recompilerr configures portable builds to store saves and settings inside `<game-folder>/recompilerr-saves/` and **strictly excludes `recompilerr-saves/` from every generated `.zip` archive**. When a new upstream build is ready, simply extract the updated `.zip` directly over your existing game folder — your binaries update cleanly while your saves stay untouched.

---

## Docker Deployment

### Prerequisites

- **Docker Engine 24+** and **Docker Compose v2** (`docker compose`) on a `linux/amd64` host.
- **Hardware recommendations:**
  - **CPU:** 4+ cores recommended (C++/Rust static recompilation projects are CPU-intensive; you can cap core usage live in Settings).
  - **RAM:** 8 GB minimum; 16 GB+ recommended for large C++/LLVM link steps or concurrent builds.
  - **Disk:** Fast SSD/NVMe strongly recommended for `/data/work` build caches; raw backups (`/data/roms`) can live on a larger HDD or NAS mount.
- **Optional credentials:**
  - **OpenCode API token** (OpenCode Zen or OpenCode Go) for AI repository discovery, recipe analysis, and error diagnostics.
  - **GitHub Personal Access Token (PAT)** (public read-only scope) to avoid GitHub's anonymous API rate limits during periodic repo checks.
  - **Google Cloud OAuth2 Desktop credentials** if you plan to use Google Drive AES-256 cloud storage.
  - **An account in a WebDAV server**, such as Nextcloud with an app password, if you plan to store the games there.

### Quick Start (`docker-compose.yml`)

Download the canonical [`docker-compose.yml`](docker-compose.yml) (or copy it directly below) and start the containers:

```bash
curl -O https://raw.githubusercontent.com/jazacar/recompilerr/main/docker-compose.yml
docker compose pull
docker compose up -d
```

```yaml
# Builds run third-party code, so these containers have no privileges and a read-only system
x-hardened: &hardened
  restart: unless-stopped
  read_only: true
  cap_drop: [ALL]
  security_opt: ["no-new-privileges:true"]
  healthcheck:
    disable: true

services:
  recompilerr-server:
    image: ghcr.io/jazacar/recompilerr/server:latest
    container_name: recompilerr-server
    restart: unless-stopped
    volumes:
      - ./data:/data
      # Optional: use separate disks for raw ROMs, compiled builds and the work cache
      # - /mnt/hdd/roms:/data/roms
      # - /mnt/ssd/builds:/data/builds
      # - /mnt/nvme/work:/data/work
      #
      # Shared with the build worker, which must have the same line. Needs a local Linux disk
      - ./worker:/worker
    environment:
      - RECOMPILERR_DATA_DIR=/data
      - RECOMPILERR_ROMS_DIR=/data/roms
      - RECOMPILERR_BUILDS_DIR=/data/builds
      - RECOMPILERR_WORK_DIR=/data/work
      - RECOMPILERR_WORKER_DIR=/worker
      # Optional: add your own reverse proxy, so that its users do not share one login limit
      # - RECOMPILERR_TRUSTED_PROXIES=recompilerr-web,192.168.1.5

  recompilerr-web:
    image: ghcr.io/jazacar/recompilerr/web:latest
    container_name: recompilerr-web
    restart: unless-stopped
    depends_on:
      - recompilerr-server
    ports:
      - "3000:80" # Web interface at http://<server-ip>:3000

  # Runs each build away from the data of the server, without any network (see SECURITY.md). It
  # restarts after every job. Its user and entrypoint must not change.
  recompilerr-build-worker:
    <<: *hardened
    image: ghcr.io/jazacar/recompilerr/server:latest
    container_name: recompilerr-build-worker
    depends_on:
      - recompilerr-server
      - recompilerr-build-proxy
    entrypoint: ["/usr/local/bin/recompilerr-server", "build-worker"]
    user: "10001:10001"
    network_mode: none
    stop_signal: SIGKILL
    environment:
      - RECOMPILERR_OOM_STALL_SECS=${RECOMPILERR_OOM_STALL_SECS:-600}
    mem_limit: ${RECOMPILERR_WORKER_MEMORY:-12g}
    pids_limit: 4096
    tmpfs:
      - /tmp:exec,mode=1777,size=${RECOMPILERR_WORKER_TMP:-2g}
    volumes:
      - ./worker:/worker
      - egress:/run/recompilerr-egress:ro

  # The only way out to the internet for the builds. It refuses private addresses.
  recompilerr-build-proxy:
    <<: *hardened
    image: ghcr.io/jazacar/recompilerr/server:latest
    container_name: recompilerr-build-proxy
    command: ["egress-proxy"]
    environment:
      - RECOMPILERR_EGRESS_EXTRA_PORTS=${RECOMPILERR_EGRESS_EXTRA_PORTS:-}
    user: "10002:10002"
    mem_limit: 256m
    pids_limit: 256
    networks:
      - egress
    volumes:
      - egress:/run/recompilerr-egress

networks:
  # Separate from the network of the server
  egress:

volumes:
  # Only holds the socket of the proxy
  egress:
```

Once the containers are running, open **`http://<server-ip>:3000`** to finish the setup wizard.

The build worker and its proxy use the same image as the server: always update the three together. On **Docker Desktop** (Windows or macOS), replace `./worker` in both places with a named volume, because shared folders there do not keep Linux permissions. The server refuses to build if they do not work.

### Container Images & Release Channels (GHCR)

Official `linux/amd64` images are published automatically to GitHub Container Registry:

- **Backend:** `ghcr.io/jazacar/recompilerr/server`
- **Frontend:** `ghcr.io/jazacar/recompilerr/web`

| Tag | Channel | Description |
| :--- | :--- | :--- |
| `latest`, `X.Y.Z` | Stable | Production releases tagged on `main` (`server-vX.Y.Z`, `web-vX.Y.Z`) |
| `X.Y.Z-rc.N` | Release Candidate | Pre-release candidates tagged from `develop` |
| `next` | Development | Latest build from `develop`; intended for testing only and may break |

### Safe Upgrades & Backups

Recompilerr containers are **stateless** — all application data lives inside your persistent `/data` volumes, and SQLite runs embedded automatic migrations on startup.

**To upgrade safely:**

```bash
# 1. (Recommended) Back up your SQLite database, JWT secret, keys, firmware, and covers
cp -a ./data/recompilerr.db ./data/jwt.secret ./data/keys ./data/firmware ./data/covers /path/to/backup/

# 2. Pull the latest images and recreate containers
docker compose pull
docker compose up -d
```

**You need that copy to go back:** an older server does not start with a database that a newer one has updated. Stop the server before you copy the database, so that the copy has the last changes. To go back, stop the server, delete `recompilerr.db-wal` and `recompilerr.db-shm` if they exist, put the copy in place and start the older version.

**First start after upgrading from a version that kept removed secrets in the database:** the server rewrites the database once to erase them. Keep free space of about the size of the database, both for `./data` and for Docker (the temporary files of the container). It takes about a minute per GB on a busy disk. Without enough space the server starts anyway, logs a warning and tries again at the next start. This is done only once: if you go back to an earlier version and remove a secret there, revoke it, because the next upgrade may not erase it.

**Installed before the build worker existed?** Builds keep running inside the server, with a warning in its log, until you copy the new [`docker-compose.yml`](docker-compose.yml): the `./worker` volume and `RECOMPILERR_WORKER_DIR` of the server, and the `recompilerr-build-worker` and `recompilerr-build-proxy` services. Remove the `/var/run/docker.sock` volume if you had it. The first build of each game then starts from zero. The old caches are not used any more: to free their space, delete the folders of the games in `./data/work` while the server is stopped, but not `.opencode`.

- **Back up regularly:** `/data/recompilerr.db`, `/data/jwt.secret` (or store `RECOMPILERR_JWT_SECRET` in your secrets manager), `/data/keys/`, `/data/firmware/`, `/data/covers/`, and `/data/roms/`.
- **Backups keep old secrets:** a backup still has the secrets that were removed or replaced after it was made, and one made by an earlier version can have even older ones. Delete the backups that you do not need, and revoke the secrets that must stop working.
- **Safe to exclude from backups:** `/data/work/` (incremental Git/CMake/Cargo build caches and temporary upload chunks that regenerate automatically) and `./worker/` (build caches of the build worker).
- **Never share `/data` with `:next`:** SQLite schema migrations are forward-only; always keep pre-release testing in a separate folder (`./data-next`).

---

## Configuration

### Volume & Multi-Disk Layout

By default, everything lives under a single `./data:/data` mount. On a homelab server with mixed drives, you can bind-mount subdirectories onto separate disks:

| Container Path | Env Variable | Contents | Storage Tip |
| :--- | :--- | :--- | :--- |
| `/data` | `RECOMPILERR_DATA_DIR` | SQLite DB (`recompilerr.db`), `jwt.secret`, `covers/`, `keys/`, `firmware/` (at most 4 GiB per console), `logs/` | Fast local SSD; **back up regularly** |
| `/data/roms` | `RECOMPILERR_ROMS_DIR` | Verified `.zip` game backups | HDD / NAS friendly (large sequential reads) |
| `/data/builds` | `RECOMPILERR_BUILDS_DIR` | Compiled portable `.zip` artifacts per OS | SSD or HDD depending on LAN download speed |
| `/data/work` | `RECOMPILERR_WORK_DIR` | Incremental Git/CMake/Cargo build caches, staging, upload chunks, OpenCode XDG data (`.opencode/`) | **NVMe / SSD strongly recommended**; safe to skip in backups |
| `/worker` | `RECOMPILERR_WORKER_DIR` | Projects, build caches and output of the build worker | **Local Linux disk, NVMe / SSD strongly recommended** (no NFS or SMB); safe to skip in backups |

### Environment Variables Reference

All runtime variables below apply to `recompilerr-server` (verified against [`recompilerr-server/src/config.rs`](recompilerr-server/src/config.rs) and [`recompilerr-server/Dockerfile`](recompilerr-server/Dockerfile)):

| Variable | Default | Description |
| :--- | :--- | :--- |
| `RECOMPILERR_HOST` | `127.0.0.1` (`0.0.0.0` in Docker) | HTTP bind address |
| `RECOMPILERR_PORT` | `8080` | HTTP listen port |
| `RECOMPILERR_DATA_DIR` | `./data` (`/data` in Docker) | Base persistent directory (SQLite DB, JWT secret, covers, keys, logs) |
| `RECOMPILERR_ROMS_DIR` | `<DATA_DIR>/roms` | Directory storing verified `.zip` game backups |
| `RECOMPILERR_BUILDS_DIR` | `<DATA_DIR>/builds` | Directory storing compiled portable `.zip` build artifacts |
| `RECOMPILERR_WORK_DIR` | `<DATA_DIR>/work` | Staging, incremental build cache, upload temp chunks, and `.opencode/` state |
| `RECOMPILERR_JWT_SECRET` | Auto-generated | HS256 JWT signing key; auto-generated and persisted to `<DATA_DIR>/jwt.secret` when unset |
| `RECOMPILERR_FORCE_AUTH` | `false` | Hard lock that keeps `api_auth_required = true` and rejects disabling authentication via Settings (`409 Conflict`). Recommended for shared or internet-reachable deployments |
| `RECOMPILERR_BUILD_RUNNER` | `auto` | Build execution mode: `auto` (build worker if `RECOMPILERR_WORKER_DIR` is set, else Docker if `/var/run/docker.sock` is mounted, else local subprocess), `worker`, `local`, or `docker`. Only `worker` isolates builds from the server, and it never falls back to another mode |
| `RECOMPILERR_WORKER_DIR` | — (`/worker` in `docker-compose.yml`) | Folder shared with the build worker. The worker runs one build at a time, whatever the concurrency in Settings |
| `RECOMPILERR_WORKER_MIN_FREE_GB` | `5` | Space that builds leave free on the disk of `/worker`. If it is lower, the server deletes idle build caches and, as a last resort, stops a build (`0` = no minimum, and builds are never stopped) |
| `RECOMPILERR_MIN_FREE_GB` | `1` | The same for the disks of `<DATA_DIR>`, `roms`, `builds` and `work`, also for uploads and imports |
| `RECOMPILERR_BUILD_SIZE_GB` | — | Space to reserve for a game that has not been built yet. Without it, the server guesses 10 GB or four times the ROM, and tries the build even if that does not fit |
| `RECOMPILERR_DOCKER_BUILD_IMAGE` | `debian:bookworm-slim` | Container image used by `DockerRunner` when `RECOMPILERR_BUILD_RUNNER` resolves to `docker` |
| `RECOMPILERR_BUILD_TIMEOUT_SECS` | `0` (no limit) | Optional hard timeout per build in seconds (`0` disables timeout, recommended for long C++/Rust builds) |
| `RECOMPILERR_BUILD_STALL_WARNING_SECS` | `900` | Show a warning in the game when a build prints nothing for this many seconds (`0` = never). It does not stop the build |
| `RECOMPILERR_OPENCODE_MODEL` | `opencode/big-pickle` | Initial default OpenCode CLI model (can be changed live in Settings) |
| `RECOMPILERR_GDRIVE_OAUTH_BROKER_URL` | — | Optional stateless Google Drive OAuth broker URL ([`tools/gdrive-oauth-broker/`](tools/gdrive-oauth-broker/README.md)) enabling one-click `drive.file` sign-in. Set to `""` to disable broker mode and require custom Google Cloud credentials (BYOC) |
| `RECOMPILERR_GDRIVE_PICKER_API_KEY` | — | Optional Google Picker browser API key override (when unset in broker mode, fetched from `<broker>/google/picker-config`) |
| `RECOMPILERR_GDRIVE_PICKER_APP_ID` | — | Optional Google Picker numeric Google Cloud project App ID override |
| `RECOMPILERR_TRUSTED_PROXIES` | empty (`recompilerr-web` in Docker) | Proxies whose `X-Real-IP` header is believed: comma-separated addresses, networks (`10.0.0.0/24`) and host names. See [Login Limit and Client Addresses](#login-limit-and-client-addresses) |
| `RECOMPILERR_LOGIN_MAX_FAILURES` | `5` | Failed logins of one username from one address before the first delay (`0` = no limit) |
| `RECOMPILERR_LOGIN_MAX_FAILURES_PER_ADDRESS` | `20` | Failed logins from one address, for any username, before the first delay (`0` = no limit) |
| `RECOMPILERR_LOGIN_BASE_DELAY_SECS` | `5` | First delay. It doubles with every further failure |
| `RECOMPILERR_LOGIN_MAX_DELAY_SECS` | `900` | Longest delay |
| `RECOMPILERR_LOGIN_RESET_SECS` | `3600` | Failures are forgotten after this time without attempts, counted from the end of the delay |
| `RUST_LOG` | `recompilerr_server=info,tower_http=info` | Standard Rust `tracing` log filter (e.g. `recompilerr_server=debug`) |
| `RECOMPILERR_SIMULATE_PIPELINE` | `false` | **Dev/testing only:** runs fast simulated discovery and builds producing synthetic `.zip` archives |
| `RECOMPILERR_DEMO_SEED` | `false` | **Dev/testing only:** seeds sample accounts and catalog when the database is empty (requires `RECOMPILERR_DEMO_PASSWORD`) |
| `RECOMPILERR_DEMO_PASSWORD` | — | Password for seeded demo accounts when `RECOMPILERR_DEMO_SEED=true` (minimum 6 characters) |

`docker-compose.yml` also reads these from the shell or from an `.env` file next to it:

| Variable | Default | Description |
| :--- | :--- | :--- |
| `RECOMPILERR_WORKER_MEMORY` | `12g` | Memory limit of each build, shared by all its processes. Large C++ projects need a lot of it to link. The build agent knows the limit. If the system kills a process of a build for lack of memory, the log of the game says so: raise this value, add RAM or swap to the server, or assign fewer CPU cores |
| `RECOMPILERR_OOM_STALL_SECS` | `600` | After such a kill, stop the build if it prints nothing and uses almost no CPU for this many seconds (short bursts do not count), because it may wait for ever for the killed process. A value that is not valid, or `0`, is the default |
| `RECOMPILERR_WORKER_TMP` | `2g` | Size of `/tmp` in the build worker. It counts as memory. Builds have a temporary folder on disk too |
| `RECOMPILERR_EGRESS_EXTRA_PORTS` | — | More ports that builds can reach on the internet, separated by commas. Only 80 and 443 by default |

### Login Limit and Client Addresses

After too many failed logins, the server answers `429 Too Many Requests` with a `Retry-After` header. It counts failures by client address (a whole /64 for IPv6), and by address and username. A username is never blocked for every address, so nobody can lock its owner out.

The server needs the real address of each client for this. It only believes the `X-Real-IP` header of the proxies in `RECOMPILERR_TRUSTED_PROXIES`, and uses the address of the connection for everyone else:

- **Default `docker-compose.yml`:** nothing to configure. The Docker image trusts the host name `recompilerr-web`, and the server looks up its current address in the Docker network. If you rename that service, set the new name.
- **External reverse proxy in front of `recompilerr-web`:** keep `recompilerr-web` and add the address of your proxy, for example `RECOMPILERR_TRUSTED_PROXIES=recompilerr-web,192.168.1.5`. Otherwise, all its users share one limit, and the server logs a warning with the address to add. For a proxy on the Docker host, that is usually the gateway of the Docker network. The proxy must add the client to `X-Forwarded-For`, as in the examples below.
- **Your own proxy connected directly to port 8080:** set its address, and make it overwrite `X-Real-IP` with the client address.
- **Server without `recompilerr-web`:** set `RECOMPILERR_TRUSTED_PROXIES=` (empty), so that no other machine can use that name.

Never list a network that has clients in it: they could write any address in the header and avoid the limit. Some Docker setups (Docker Desktop, rootless mode, IPv6 clients of an IPv4-only network) replace the client address before it reaches the containers, and then those clients share one limit.

### Reverse Proxy & Networking Requirements

The official `recompilerr-web` container ships with an optimized [`nginx.conf`](recompilerr-web/nginx.conf) that proxies `/api/` to `recompilerr-server:8080`. If you place an **external reverse proxy** (Nginx, Caddy, Traefik, NPM, Pangolin, etc.) in front of Recompilerr, add it to [`RECOMPILERR_TRUSTED_PROXIES`](#login-limit-and-client-addresses) and make sure it satisfies these requirements:

1. **Unbuffered SSE streaming (`/api/v1/events`):** Disable proxy buffering and caching (`proxy_buffering off; proxy_cache off;`) and raise read/send timeouts (e.g. `3600s`) so live build progress and terminal logs stream smoothly without timing out.
2. **Chunked multi-GB uploads (`PATCH /api/v1/uploads/:id`):** Allow request bodies of **at least 64 MB** (`128 MB` recommended, matching `client_max_body_size 128m;`).
3. **Console firmware (`POST /api/v1/consoles/:id/firmware`, only if you use it):** It arrives in a single request, which can have up to 4 GiB. Allow the size of your archive in that path, without buffering the request.

> [!TIP]
> **Networking Recommendation:** Recompilerr is built for a **private LAN** or **mesh VPN** (**Tailscale**, **WireGuard**, **Nebula**). Avoid exposing the admin interface directly to the public internet.

<details>
<summary>Reverse proxy configuration examples (Nginx &amp; Caddy)</summary>

#### Nginx

```nginx
server {
    listen 443 ssl http2;
    server_name recompilerr.example.internal;

    # Allow 64 MB+ chunks for resumable multi-GB ROM uploads
    client_max_body_size 128m;

    # Only to upload the firmware of a console
    location ~ ^/api/v1/consoles/[^/]+/firmware$ {
        client_max_body_size 4100m;
        proxy_request_buffering off;
        proxy_pass http://127.0.0.1:3000;
        proxy_http_version 1.1;
        proxy_set_header Host $host;
        proxy_set_header X-Real-IP $remote_addr;
        proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for;
        proxy_set_header X-Forwarded-Proto $scheme;
        proxy_read_timeout 3600s;
    }

    location / {
        proxy_pass http://127.0.0.1:3000;
        proxy_http_version 1.1;
        proxy_set_header Host $host;
        proxy_set_header X-Real-IP $remote_addr;
        proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for;
        proxy_set_header X-Forwarded-Proto $scheme;
        proxy_set_header Connection "";

        # Required for real-time Server-Sent Events (/api/v1/events)
        proxy_buffering off;
        proxy_cache off;
        proxy_read_timeout 3600s;
        proxy_send_timeout 3600s;
    }
}
```

#### Caddy

```caddyfile
recompilerr.example.internal {
    reverse_proxy 127.0.0.1:3000 {
        # Flush immediately so /api/v1/events (SSE) streams in real time
        flush_interval -1
    }
}
```

</details>

---

## Security

> [!WARNING]
> **Builds Execute Third-Party Code — Understand Runner Trade-Offs**
>
> Recompilerr clones and compiles upstream community repositories.
>
> - **Build worker (default `docker-compose.yml`):** each build runs in its own container, as a user without privileges, without access to `/data`, to other games or to any network. It only reaches public internet addresses, through a proxy. The OpenCode token stays in the server.
> - **`LocalSubprocessRunner` (without a worker):** builds run inside the `recompilerr-server` container (`nice` + `taskset` enforce CPU limits, **not** a security sandbox). A malicious build script could read `/data`.
> - **`DockerRunner` (`/var/run/docker.sock` mounted):** not recommended. The Docker socket effectively grants the server container host-root-equivalent privileges.
>
> Isolation has limits: see [`SECURITY.md`](SECURITY.md). Review the selected upstream repository before compiling, use a dedicated revocable OpenCode token and minimal-scope GitHub PAT, and run Recompilerr on a dedicated VM or isolated homelab host.

Additional security design highlights:

- **Authentication & RBAC:** Argon2id password hashing, signed HS256 JWT tokens, and strict `ADMIN` / `USER` role enforcement with automatic response redaction.
- **Login Limit:** Failed logins are limited by address and by address + username, with increasing delays ([details](#login-limit-and-client-addresses)).
- **Cloud Encryption:** All `.zip` archives transferred to or stored on Google Drive use streaming **WinZip AES-256** encryption protected by the administrator's global ZIP password. On a WebDAV server it is optional and off by default, so whoever can read that account can read the files.
- **Secret Handling:** API keys and OAuth2 refresh tokens are masked in all API responses and OpenAPI schemas; GitHub tokens and `RECOMPILERR_JWT_SECRET` are never passed as environment variables to build subprocesses.

Read the full threat model and vulnerability disclosure instructions in **[`SECURITY.md`](SECURITY.md)**.

---

## Advanced Deployment & Development

<details>
<summary>Pre-release &amp; testing environment (<code>docker-compose.next.yml</code>)</summary>

Run bleeding-edge `:next` builds or `:X.Y.Z-rc.N` release candidates side-by-side with production using [`docker-compose.next.yml`](docker-compose.next.yml). It uses an isolated `./data-next` directory and binds to `127.0.0.1:3001` by default:

```bash
curl -O https://raw.githubusercontent.com/jazacar/recompilerr/main/docker-compose.next.yml
docker compose -f docker-compose.next.yml up -d
```

To test a specific release candidate tag:

```bash
RECOMPILERR_TAG=0.1.0-rc.1 docker compose -f docker-compose.next.yml up -d
```

Never point `docker-compose.next.yml` at your production `./data` directory.

</details>

<details>
<summary>Headless server-only deployment &amp; custom frontend origin (<code>VITE_API_BASE_URL</code>)</summary>

Run only the REST/SSE backend (for custom clients or separate frontend hosting):

```bash
docker run -d \
  --name recompilerr-server \
  --restart unless-stopped \
  -p 8080:8080 \
  -v ./data:/data \
  -v /mnt/hdd/roms:/data/roms \
  -v /mnt/ssd/builds:/data/builds \
  -v /mnt/nvme/work:/data/work \
  ghcr.io/jazacar/recompilerr/server:latest
```

To build `recompilerr-web` pointing at an external backend URL:

```bash
cd recompilerr-web
docker build \
  --build-arg VITE_API_BASE_URL=https://api.recompilerr.example.internal \
  -t recompilerr-web:custom .
```

</details>

<details>
<summary>Offline Docker <code>.tar.gz</code> image exports (<code>export-docker.sh</code>)</summary>

Export portable `linux/amd64` Docker images for air-gapped hosts or VMs using the included scripts:

```bash
# Export server and web images to ./dist-docker/*.tar.gz
./recompilerr-server/export-docker.sh
./recompilerr-web/export-docker.sh

# On the target host, load both archives:
docker load -i recompilerr-server-<version>-linux-amd64.tar.gz
docker load -i recompilerr-web-<version>-linux-amd64.tar.gz
```

</details>

<details>
<summary>Local development (Rust backend &amp; React 19 frontend)</summary>

```bash
# 1. Backend (Axum + SQLite on http://127.0.0.1:8080)
cd recompilerr-server
cargo clippy --all-targets -- -D warnings && cargo test
RECOMPILERR_SIMULATE_PIPELINE=true cargo run

# 2. Frontend (Vite dev server on http://127.0.0.1:5173, proxies /api -> 8080)
cd recompilerr-web
npm ci
npm run typecheck && npm test && npm run build
npm run dev
```

OpenAPI 3.1 documentation is served dynamically at `http://127.0.0.1:8080/api/v1/openapi.json`.

</details>

<details>
<summary>Monorepo structure &amp; package documentation</summary>

```text
recompilerr/
├── recompilerr-server/       # Rust backend (Axum + SQLx SQLite WAL + OpenAPI 3.1 + SSE + OpenCode CLI v2)
├── recompilerr-web/          # Decoupled React 19 + TypeScript + Vite + Nginx web interface
├── docs/screenshots/         # Copyright-free UI screenshots & social preview assets
├── docker-compose.yml        # Production Docker Compose deployment from GHCR
├── docker-compose.next.yml   # Isolated pre-release environment (:next / :X.Y.Z-rc.N)
├── AGENTS.md                 # Monorepo architecture & engineering guidelines
├── CONTRIBUTING.md           # Contribution workflow, new adapters & release process
├── SECURITY.md               # Security model, build isolation & reporting
└── LICENSE                   # MIT License
```

- **Backend docs:** [`recompilerr-server/README.md`](recompilerr-server/README.md) · [`recompilerr-server/AGENTS.md`](recompilerr-server/AGENTS.md) · [`recompilerr-server/CHANGELOG.md`](recompilerr-server/CHANGELOG.md)
- **Frontend docs:** [`recompilerr-web/README.md`](recompilerr-web/README.md) · [`recompilerr-web/AGENTS.md`](recompilerr-web/AGENTS.md) · [`recompilerr-web/CHANGELOG.md`](recompilerr-web/CHANGELOG.md)

</details>

---

## Contributing

Contributions of all kinds are welcome — especially new **console adapters** (`ConsoleAdapter` for N64 / Xbox 360), **cloud storage providers** (`CloudStorageProvider` for Dropbox / OneDrive / S3), **macOS Apple Silicon** packaging, and **i18n translations**.

- Read **[`CONTRIBUTING.md`](CONTRIBUTING.md)** for branch conventions (`develop` for PRs, `main` for releases), local test requirements, and tag-based release instructions.
- Follow our **[`CODE_OF_CONDUCT.md`](CODE_OF_CONDUCT.md)** and strict no-ROMs / no-copyrighted-assets legal policy.

### License

Recompilerr is open-source software licensed under the **[MIT License](LICENSE)**.
