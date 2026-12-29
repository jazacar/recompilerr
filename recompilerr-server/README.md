# recompilerr-server

Self-hosted Rust backend for **Recompilerr** — static recompilation server for console game dumps (Nintendo Switch V1 and Nintendo Switch 2, with pluggable console adapters for N64 and Xbox 360).

> Looking for the full project overview, UI screenshots, end-user guide, or Docker Compose setup? See the root [`README.md`](../README.md).

## Architecture

Follows pragmatic Playbook simplicity (no `domain/`, no `usecases/`, no `mappers/`):

- `src/data/model/` — All-in-one JSON + OpenAPI models (one struct/enum per file, `snake_case`).
- `src/data/local/` — SQLite pool with WAL mode, foreign keys, and embedded auto-migrations (`migrations/001_initial.sql`).
- `src/data/repo/` — Separate repository traits and SQLx implementations for zero-mock testing with in-memory fakes.
- `src/engine/` — Pluggable `ConsoleAdapter` (`SwitchAdapter`), `AiProvider` (`OpenCodeProvider`), `BuildRunner` (`WorkerRunner`, which isolates builds in a separate container, `DockerRunner` and `LocalSubprocessRunner`), `PortablePackager`, and `RecompScheduler` (blackout windows + background build queue + weekly discovery loop).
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
| `RECOMPILERR_BUILD_RUNNER` | `auto` | `auto` (worker if `RECOMPILERR_WORKER_DIR` is set, else detects `/var/run/docker.sock`), `worker`, `local`, or `docker` |
| `RECOMPILERR_WORKER_DIR` | — (`/worker` in `docker-compose.yml`) | Folder shared with the build worker. The worker runs one build at a time, whatever the concurrency in Settings |
| `RECOMPILERR_WORKER_MIN_FREE_GB` | `5` | Space that builds leave free on the disk of `/worker`. If it is lower, the server deletes idle build caches and, as a last resort, stops a build (`0` = no minimum, and builds are never stopped) |
| `RECOMPILERR_MIN_FREE_GB` | `1` | The same for the disks of `<DATA_DIR>`, `roms`, `builds` and `work`, also for uploads and imports |
| `RECOMPILERR_BUILD_SIZE_GB` | — | Space to reserve for a game that has not been built yet. Without it, the server guesses 10 GB or four times the ROM, and tries the build even if that does not fit |
| `RECOMPILERR_DOCKER_BUILD_IMAGE` | `debian:bookworm-slim` | Container image used by `DockerRunner` when Docker mode is active |
| `RECOMPILERR_BUILD_TIMEOUT_SECS` | `0` (no limit) | Optional max build duration in seconds (`0` = no timeout) |
| `RECOMPILERR_BUILD_STALL_WARNING_SECS` | `900` | Show a warning in the game when a build prints nothing for this many seconds (`0` = never). It does not stop the build |
| `RECOMPILERR_OPENCODE_MODEL` | `opencode/big-pickle` | Default OpenCode CLI model for discovery, build orchestration, and diagnostics |
| `RECOMPILERR_OPENCODE_FALLBACK_MODEL` | `auto` | Default OpenCode fallback model (`auto`, `none`, or a specific `provider/model` identifier) |
| `RECOMPILERR_GDRIVE_OAUTH_BROKER_URL` | — | Optional stateless Google Drive OAuth broker base URL (`tools/gdrive-oauth-broker/`) enabling one-click `drive.file` sign-in. Set to `""` to explicitly disable broker mode and enforce BYOC-only credentials |
| `RECOMPILERR_GDRIVE_PICKER_API_KEY` | — | Optional Google Picker browser API key override (when unset in broker mode, fetched from `<broker>/google/picker-config`) |
| `RECOMPILERR_GDRIVE_PICKER_APP_ID` | — | Optional Google Picker numeric Cloud project App ID override |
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

## Console of a ROM

`console_id` of an upload or an import is the ID of a console, or `auto` to deduce it from the names in the `.zip`, which also works if it is encrypted. `POST /api/v1/consoles/detect` gives the same result from a list of names, before sending anything.

- **`auto` does not find it:** the answer is 409 `console_undetermined`. An upload keeps its file: send `/complete` again with `{ "console_id": "switch" }`. It waits for 24 hours and uses disk space meanwhile. A restart of the server deletes it, as any upload that did not end. `GET /api/v1/uploads` lists it with `awaits_console`, and `DELETE /api/v1/uploads/{id}` cancels it. An import stores nothing, so send it again with a console.
- **A chosen console that does not match the names** is accepted. `console_warning` in the answer and the log of the game say why it can be wrong.
- **A `.zip` without any game** gets 400 `zip_without_game`, and nothing is stored. That is only when all its files are certainly something else, such as documents or pictures.

Uploads and imports from Google Drive are checked when Recompilerr has the whole file. Imports from WebDAV are checked before anything is copied.

## WebDAV storage

The games are stored in Nextcloud or in any other WebDAV server. The disk of Recompilerr is only a work area.

### Connection

An administrator connects it in **Settings → Storage**, with an address, a user and a password:

- **Nextcloud:** use the WebDAV address that the settings of Files show, which has `/remote.php/dav/files/` and the ID of the user, and an app password.
- **Other servers:** use the address of the WebDAV folder. If its certificate is from your own authority, add the certificate of that authority too. `http://` works, but it sends the password and the files without encryption.

Before it saves the connection, Recompilerr tries all that it needs in a folder that it deletes at the end. It keeps its files in a folder of its own in the account, and never changes the others.

`.recompilerr/storage-id` in that folder identifies the storage: do not delete it. With it, the games stay after a change of the address or the password. Connecting another storage hides the games of the first one until it is connected again, and does not move any file.

### Encryption

Files are stored as they are, so whoever can read the account can open them. With `encrypt_files` (off by default), the new ones get the ZIP password of Recompilerr, and the ones that were already there do not change. That password cannot be changed while a stored file needs it. Google Drive always encrypts its files.

### Known limits

- **It is not a backup of the server.** The database, the settings and the covers are only on the server: [copy them too](../README.md#safe-upgrades--backups).
- Only one storage is active at a time, and files cannot be moved from one to another.
- Each build needs space on the disk of the server for the ROM, the build and its package.
- It is tested with Nextcloud, Apache (`mod_dav`) and rclone. The ones of Synology, QNAP and TrueNAS are not tested.
- Do not connect two Recompilerr servers to the same new folder at the same moment. One of them can keep another ID, and then it says that the storage is not the same: connect it again.

### Imports

`POST /api/v1/cloud/import-rom` accepts a `.zip` of any folder of the account, and only reads it: it is never moved, changed or deleted. Its password, if it has one, must be the ZIP password of Recompilerr.

- **Without encryption**, or if the file already has the ZIP password, the WebDAV server copies it. Recompilerr only reads the list of files of the `.zip`, and uses no local disk. The game log says `[Cloud] Copied inside WebDAV`.
- **With `encrypt_files`**, or if the server refuses to copy, Recompilerr downloads the file, encrypts it if needed and uploads it. That needs the size of the file on the local disk, or twice the size with encryption, and the upload has the limit of the [last section](#size-of-an-upload). The game log says `[Cloud] Downloaded and uploaded to WebDAV`.

A large file can take minutes. After 50 seconds the request answers 409 `cloud_import_running`, before a proxy closes it, and the import goes on. It also goes on if the client leaves. The same request again waits for it, and does not start another one. With `"background": true`, the answer is 202 from the start. `GET /api/v1/cloud/imports` lists the last imports, with their step and how they ended. After a restart, an import that was running is either `completed` or `interrupted`. What an interrupted one stored is deleted. The WebDAV server can go on with a copy after Recompilerr stopped or gave up waiting for its answer, so Recompilerr looks for its file every 10 minutes for 12 hours, and `cleanup_pending` is `true` meanwhile.

### Builds

The server downloads the ROM to its own disk for each build, and uploads the packages to `builds/<game>/<build>/`. Nothing of it stays on the disk of the server, except the build cache. A package only has the ZIP password if `encrypt_files` was on when the build started, and `encrypted` says it in each build. Downloads go through Recompilerr, so users do not need the WebDAV account.

If a package cannot be uploaded, it stays on the disk of the server, and only its upload is tried again: after 1, 5, 15, 30 and then every 60 minutes, and after a restart. This is the same with Google Drive. `pending_uploads` of the game says what waits, why, and how much disk space it takes (`size_bytes`). That space is reserved, so other builds can have to wait for it. A game that was never built asks for 10 GB or more (see `RECOMPILERR_BUILD_SIZE_GB`), so on a small disk even a small package can hold it back until the cloud works again or the package is deleted. An administrator can try the uploads at once with `POST /api/v1/games/:id/pending-uploads/retry`, or delete a finished build that waits with `DELETE /api/v1/games/:id/pending-uploads/:upload_id`. A new build of the same platform replaces the one that waits.

An administrator can also delete one build of the library with `DELETE /api/v1/games/:id/builds/:build_id`. The game, its ROM and its other builds stay, and the newest build that is left for that platform becomes the current one. The automatic update does not build that version again: it waits for a newer commit of the project.

### Exports

`POST /api/v1/games/:id/export-cloud` puts a copy of a build in `downloads/<export>/`, for the user. Recompilerr never deletes it, not even with its game. The WebDAV server makes the copy itself. Only to add the ZIP password, or if the server refuses to copy, Recompilerr downloads the build and uploads it, with the limit of the [last section](#size-of-an-upload).

As with the imports, after 50 seconds the request answers 409 `cloud_export_running` and the export goes on, and with `"background": true` the answer is 202 from the start. `GET /api/v1/cloud/exports` lists the last ones. That list is empty after a restart, and an export that was running has to be repeated: it leaves no file.

### Deletions

The ROM and the builds of a deleted game, and the old builds that `retention` removes, go to the trash of Nextcloud. Other servers delete them for good. The empty folder of the game stays in `builds/`. Nextcloud copies the file to its trash, which takes minutes for a large one, if the folder of Recompilerr is in an external storage or shared by another account. In that second case, both accounts get a copy. The game disappears at once, and the storage cannot be changed until the deletion ends.

If a file cannot be deleted, the server tries again later, up to once an hour, also after a restart.

### Size of an upload

**Nextcloud** needs no change with its official Apache image. A file of more than 95 MiB goes in parts of that size, which Nextcloud joins at the end, so the limit is only for each part. A part that is cut is sent again alone.

- The address must be the one that the settings of Files show, with `/remote.php/dav/files/` and the ID of the user. With the old one, `/remote.php/webdav/`, each file goes in one request.
- Behind nginx, `client_max_body_size` must allow at least one part: set it to `100m` or more. The same goes for any other proxy with a limit.
- While Nextcloud joins the parts, it can need free space for the file twice.
- If an upload fails, Recompilerr deletes its parts, also after a restart. Nextcloud deletes what is left with its daily background job, after 24 hours without changes. They are not in the files or in the trash of the account.

In the other servers a file goes in one request. Most of them, and the proxies in front of them, refuse one over a limit, and ROMs are often larger. Raise it in each one:

| Where | Setting | Default |
|---|---|---|
| Docker image of Nextcloud, only with its old address | `APACHE_BODY_LIMIT`, in bytes (`0` = no limit) | 1 GiB |
| Apache | `LimitRequestBody`, in bytes (`0` = no limit) | 1 GiB |
| nginx | `client_max_body_size` (`0` = no limit) | 1 MB |

Recompilerr asks the server before a large upload starts, so a file over the limit is refused at once. With nginx in front of the server, add `proxy_request_buffering off;` too: without it, nginx hides that answer, and the error only comes when Recompilerr has the whole file. Nothing stays in the WebDAV storage. The received file waits on the disk of Recompilerr for 2 hours, to complete the upload after raising the limit. Cancel the upload to delete it before.

## Quick Start

```bash
# Run locally with demo catalog & simulated pipeline
RECOMPILERR_DEMO_SEED=true RECOMPILERR_DEMO_PASSWORD='choose-a-password' RECOMPILERR_SIMULATE_PIPELINE=true cargo run

# Run full unit + HTTP integration test suite
cargo test

# Attack the real docker-compose.yml with harmless projects (needs Docker; CI runs it too)
docker build -t recompilerr-server:isolation . && python3 tests/isolation/run.py recompilerr-server:isolation

# Try the WebDAV client with real Nextcloud, Apache and rclone servers (needs Docker; CI does not run it)
python3 tests/webdav/run.py
```

## Docker (End-user guide)

The image is **self-contained**: it includes the Rust binary, SQLite, **OpenCode CLI v2**, a Rust toolchain with `x86_64-pc-windows-gnu` cross-compilation, and C/C++ compilers (`clang`, `lld`, `cmake`, `ninja`, `mingw-w64`), and current shader tools (shaderc, glslang, SPIRV-Tools). It also has a virtual display, in which the build agent starts each finished Linux and Steam Deck game to find faults before the game is ready. No external database is needed.

### Option 1 — Full deployment with Docker Compose (recommended)

Starts the server and the web interface (`recompilerr-web`) connected to each other.

Use the [`docker-compose.yml`](../docker-compose.yml) of the repository. It also starts the build worker, which keeps the code of the projects away from the data of the server, and its proxy.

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

> **Builds are not isolated in this option.**  
> They run in subprocesses inside the container of the server (`LocalSubprocessRunner`), and can read everything in `/data`. Use it only with projects that you trust, or use Option 1: see [`SECURITY.md`](../SECURITY.md).

### Automatic publishing to GitHub Container Registry (GHCR)

GitHub Actions runs `cargo clippy` + the tests (with `cargo nextest`) and publishes `ghcr.io/jazacar/recompilerr/server` (`linux/amd64`):

| Trigger | Image tags |
|---|---|
| Merge to `develop` | `next` |
| `server-vX.Y.Z-rc.N` tag | `X.Y.Z-rc.N` |
| `server-vX.Y.Z` tag on `main` | `X.Y.Z` and `latest` |

See [Releases](../CONTRIBUTING.md#releases-maintainers) for the steps.

### OpenCode CLI Pinning & Updates

`recompilerr-server/Dockerfile` pins **OpenCode CLI v2** to an exact `anomalyco/opencode` GitHub Release (`OPENCODE_VERSION`) and verifies the archive's SHA-256 (`OPENCODE_SHA256_AMD64` for `opencode-linux-x64-baseline.tar.gz`, `OPENCODE_SHA256_ARM64` for `opencode-linux-arm64.tar.gz`) as well as `opencode --version` during the image build. Using the `x64-baseline` archive on `amd64` ensures the container also runs on x86-64 hosts and VMs without AVX2.

#### Why updates use a scheduled GitHub Actions workflow

- **Official container image (`ghcr.io/anomalyco/opencode`) — not compatible:** upstream publishes versioned multi-arch images, but they are built on Alpine Linux with the `musl`-linked binary (`cli-linux-x64-baseline-musl`). Copying `/usr/local/bin/opencode` into `debian:bookworm-slim` (glibc) fails at runtime with a missing `libc.musl-x86_64.so.1`.
- **Renovate custom manager — rejected:** replacing the existing native `.github/dependabot.yml` configuration adds migration churn, and hosted Renovate's regex manager does not automatically update detached `SHA256SUMS` digests without custom `postUpgradeTasks`.
- **Scheduled GitHub Actions workflow (`.github/workflows/update-opencode.yml`) — chosen:** runs weekly on Mondays (and on manual `workflow_dispatch`), queries `anomalyco/opencode` for the latest stable `v2.x.y` release, cross-checks `SHA256SUMS` against GitHub's release asset digests, updates `recompilerr-server/Dockerfile`, and opens/updates a PR against `develop` while keeping Dependabot unchanged for all other ecosystems. Note that GitHub requires *"Allow GitHub Actions to create and approve pull requests"* in repository Actions settings, and PRs opened with `GITHUB_TOKEN` need a close/reopen (or follow-up push) to trigger `Server CI` before merging.

#### Manual version bump

Run the updater script from the repository root (or trigger **Update OpenCode CLI** in GitHub Actions):

```bash
# Update to the latest stable OpenCode CLI v2 release
.github/scripts/update-opencode.sh

# Or pin a specific v2.x.y release
.github/scripts/update-opencode.sh --version 2.6.7
```

You can also edit `OPENCODE_VERSION`, `OPENCODE_SHA256_AMD64`, and `OPENCODE_SHA256_ARM64` in `recompilerr-server/Dockerfile` directly using the `SHA256SUMS` asset attached to the corresponding `anomalyco/opencode` GitHub Release.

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
