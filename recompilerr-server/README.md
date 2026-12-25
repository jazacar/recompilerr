# recompilerr-server

Self-hosted Rust backend for **Recompilerr** — static recompilation server for console game dumps (Nintendo Switch V1, with pluggable console adapters for N64 and Xbox 360).

> Looking for the full project overview, UI screenshots, end-user guide, or Docker Compose setup? See the root [`README.md`](../README.md).

## Architecture

Follows pragmatic Playbook simplicity (no `domain/`, no `usecases/`, no `mappers/`):

- `src/data/model/` — All-in-one JSON + OpenAPI models (one struct/enum per file, `snake_case`).
- `src/data/local/` — SQLite pool with WAL mode, foreign keys, and embedded auto-migrations (`migrations/001_initial.sql`).
- `src/data/repo/` — Separate repository traits and SQLx implementations for zero-mock testing with in-memory fakes.
- `src/engine/` — Pluggable `ConsoleAdapter` (`SwitchAdapter`), `AiProvider` (`OpenCodeProvider`), `BuildRunner` (`DockerRunner` with automatic `LocalSubprocessRunner` fallback), `PortablePackager`, and `RecompScheduler` (blackout windows + background build queue + weekly discovery loop).
- `src/api/` — Versioned `/api/v1/*` Axum REST & SSE routes, JWT RBAC middleware, and OpenAPI 3.1 spec at `/api/v1/openapi.json`.
- `src/di/app_state.rs` — Single dependency injection container.

## Environment Variables

| Variable | Default | Description |
|---|---|---|
| `RECOMPILERR_HOST` | `127.0.0.1` | Bind host (`0.0.0.0` in Docker) |
| `RECOMPILERR_PORT` | `8080` | HTTP port |
| `RECOMPILERR_DATA_DIR` | `./data` | Base persistent directory (SQLite DB, JWT secret, covers, keys, logs) |
| `RECOMPILERR_ROMS_DIR` | `<DATA_DIR>/roms` | Verified `.zip` game dumps |
| `RECOMPILERR_BUILDS_DIR` | `<DATA_DIR>/builds` | Compiled portable `.zip` artifacts |
| `RECOMPILERR_WORK_DIR` | `<DATA_DIR>/work` | Staging, build cache, and chunked upload temp files |
| `RECOMPILERR_JWT_SECRET` | Auto-generated | Persisted to `<DATA_DIR>/jwt.secret` when unset |
| `RECOMPILERR_BUILD_RUNNER` | `auto` | `auto` (detects `/var/run/docker.sock`), `local`, or `docker` |
| `RECOMPILERR_DOCKER_BUILD_IMAGE` | `debian:bookworm-slim` | Container image used by `DockerRunner` when Docker mode is active |
| `RECOMPILERR_BUILD_TIMEOUT_SECS` | `0` (no limit) | Optional max build duration in seconds (`0` = no timeout) |
| `RECOMPILERR_BUILD_STALL_WARNING_SECS` | `900` | Show a warning in the game when a build prints nothing for this many seconds (`0` = never). It does not stop the build |
| `RECOMPILERR_OPENCODE_MODEL` | `opencode/big-pickle` | Default OpenCode CLI model for discovery, build orchestration, and diagnostics |
| `RECOMPILERR_TRUSTED_PROXIES` | empty (`recompilerr-web` in Docker) | Proxies whose `X-Real-IP` header is believed: comma-separated addresses, networks (`10.0.0.0/24`) and host names. See [the main README](../README.md#login-limit-and-client-addresses) |
| `RECOMPILERR_LOGIN_MAX_FAILURES` | `5` | Failed logins of one username from one address before the first delay (`0` = no limit) |
| `RECOMPILERR_LOGIN_MAX_FAILURES_PER_ADDRESS` | `20` | Failed logins from one address, for any username, before the first delay (`0` = no limit) |
| `RECOMPILERR_LOGIN_BASE_DELAY_SECS` | `5` | First delay. It doubles with every further failure |
| `RECOMPILERR_LOGIN_MAX_DELAY_SECS` | `900` | Longest delay |
| `RECOMPILERR_LOGIN_RESET_SECS` | `3600` | Failures are forgotten after this time without attempts, counted from the end of the delay |
| `RUST_LOG` | `recompilerr_server=info,tower_http=info` | Standard Rust `tracing` log filter |
| `RECOMPILERR_SIMULATE_PIPELINE` | `false` | Fast simulated discovery/build producing genuine portable `.zip` packages |
| `RECOMPILERR_DEMO_SEED` | `false` | Seeds demo accounts & Switch catalog when database is empty (requires `RECOMPILERR_DEMO_PASSWORD`) |
| `RECOMPILERR_DEMO_PASSWORD` | — | Password for the seeded demo accounts, including `admin` (at least 6 characters) |

## Quick Start

```bash
# Run locally with demo catalog & simulated pipeline
RECOMPILERR_DEMO_SEED=true RECOMPILERR_DEMO_PASSWORD='choose-a-password' RECOMPILERR_SIMULATE_PIPELINE=true cargo run

# Run full unit + HTTP integration test suite
cargo test
```

## Docker (End-user guide)

The image is **self-contained**: it includes the Rust binary, SQLite, **OpenCode CLI v2**, a Rust toolchain with `x86_64-pc-windows-gnu` cross-compilation, and C/C++ compilers (`clang`, `lld`, `cmake`, `ninja`, `mingw-w64`). No external database is needed.

### Option 1 — Full deployment with Docker Compose (recommended)

Starts the server and the web interface (`recompilerr-web`) connected to each other:

```yaml
services:
  recompilerr-server:
    image: ghcr.io/jazacar/recompilerr/server:latest
    container_name: recompilerr-server
    restart: unless-stopped
    volumes:
      - ./data:/data
      # Optional: separate input (raw ROMs) and output (compiled builds) folders
      # - /mnt/hdd/roms:/data/roms
      # - /mnt/ssd/builds:/data/builds
      # - /mnt/nvme/work:/data/work
      #
      # Optional (advanced isolation): run each build in an ephemeral container
      # - /var/run/docker.sock:/var/run/docker.sock
    environment:
      - RECOMPILERR_DATA_DIR=/data
      - RECOMPILERR_ROMS_DIR=/data/roms
      - RECOMPILERR_BUILDS_DIR=/data/builds
      - RECOMPILERR_WORK_DIR=/data/work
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
```

Start it:
```bash
docker compose up -d
```
The first time you open `http://<server-ip>:3000`, the **setup wizard** guides you through creating the administrator account and connecting your OpenCode token.

### Option 2 — Server only (headless / API for other clients)

```bash
# Simple mode (a single volume for the database, ROMs and builds)
docker run -d \
  --name recompilerr-server \
  --restart unless-stopped \
  -p 8080:8080 \
  -v ./data:/data \
  ghcr.io/jazacar/recompilerr/server:latest

# Custom paths mode (ROMs on HDD, builds on SSD, work cache on NVMe)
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

> **What happens if `/var/run/docker.sock` is not mounted?**  
> The server automatically switches to local mode (`LocalSubprocessRunner`). It builds in subprocesses with a separate temporary folder each, inside the container itself, and still honors the CPU core limit configured in Settings. This is not a security sandbox: see [`SECURITY.md`](../SECURITY.md).

### Automatic publishing to GitHub Container Registry (GHCR)

GitHub Actions runs `cargo clippy` + the tests (with `cargo nextest`) and publishes `ghcr.io/jazacar/recompilerr/server` (`linux/amd64`):

| Trigger | Image tags |
|---|---|
| Merge to `develop` | `next` |
| `server-vX.Y.Z-rc.N` tag | `X.Y.Z-rc.N` |
| `server-vX.Y.Z` tag on `main` | `X.Y.Z` and `latest` |

See [Releases](../CONTRIBUTING.md#releases-maintainers) for the steps.

### Local export in 1 click / 1 command

- **1 command (terminal):** `./export-docker.sh`
- **1 click (Finder on macOS):** double-click **`export-docker.command`**

The script takes the version from the latest `server-v*` git tag (or from `--version`), builds the image tagged `recompilerr-server:<version>` + `latest` for `linux/amd64`, and writes the portable package to `./dist-docker/recompilerr-server-<version>-linux-amd64.tar.gz`.

```bash
# Export a .tar.gz file to copy to your Linux VM (linux/amd64 by default)
./export-docker.sh

# On your VM, load the exported image:
docker load -i recompilerr-server-1.0.0-linux-amd64.tar.gz

# Useful options:
./export-docker.sh --version 1.0.0                # Set the version by hand
./export-docker.sh --platform native              # Build for the local architecture
./export-docker.sh --push ghcr.io/<your-user>     # Publish directly to a Docker registry
./export-docker.sh --dry-run                      # Show the commands without running Docker
```
