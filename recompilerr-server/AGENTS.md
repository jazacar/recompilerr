# AGENTS.md — `recompilerr-server`

Architecture, design, layering and development rules for agents and developers working on the **Recompilerr** backend (a self-hosted static game recompilation server written in **Rust**).

---

## 1. Project Context and Principles

- **What it is:** a REST + SSE API server and background build engine that ingests console `.zip` dumps (Nintendo Switch V1 initially, extensible to N64, Xbox 360, etc.), finds static recompilation repositories with **OpenCode CLI v2**, builds portable executables ready to double-click (Windows x64 initially, prepared for Linux/macOS), and manages multiple users, CPU quotas, quiet hours and automatic cover art.
- **Strict decoupling:** `recompilerr-server` and `recompilerr-web` are **two independent packages in the same monorepo**, with no shared code or types. The only contract between the backend and its clients (the current web app or a future native Android app) is the versioned `/api/v1/*` API, the `/api/v1/events` SSE stream and the OpenAPI 3.1 schema at `/api/v1/openapi.json`.
- **Self-contained container with stateless code:** all persistent data (SQLite, `jwt.secret`, cover art, `prod.keys`, console firmware, ROMs, portable builds, repository caches and OpenCode data) lives exclusively under `RECOMPILERR_DATA_DIR` (`/data` in Docker) or its configurable volumes (`ROMS_DIR`, `BUILDS_DIR`, `WORK_DIR`). Updating the Docker image must never lose data.

---

## 2. Architectural Philosophy (Pragmatic Playbook)

This project adapts the Playbook's philosophy of pragmatic simplicity:

1. **No overengineering:**
   - **DO NOT create** `domain/`, `usecases/`, `interactors/` or `mappers/` folders.
   - **DO NOT duplicate** models as `Entity` + `Dto` + `DomainModel` + `ResponseModel`.
2. **"All-in-One" models (`src/data/model/`):**
   - A single `snake_case` `struct` or `enum` derives `Serialize`, `Deserialize` and `utoipa::ToSchema`, and travels untransformed from the repository to the HTTP handler and the SSE event.
   - **One item per file:** each model `struct`/`enum` lives in its own `.rs` file (e.g. `game.rs`, `game_status.rs`, `opencode_quota_window.rs`).
3. **Trait + Impl repositories (`src/data/repo/`):**
   - Each persisted entity defines its interface in `<entity>_repository.rs` and its SQLx implementation in `<entity>_repository_impl.rs`.
   - This lets all logic be tested with **in-memory Fakes** (`tests/fakes/`) and no mocking frameworks.
4. **Single DI container (`src/di/app_state.rs`):**
   - `AppState` holds every dependency (`Arc<ServerConfig>`, repositories, `ConsoleRegistry`, `AiProvider`, `DiscoveryService`, `CoverFetcher`, `BuildRunner`, `RecompScheduler`, `ActiveGames`, `StorageGate`, `StorageSwitch`, `upload_sessions`, `sse_tx`).
   - It exposes `AppState::from_config(...)` for production/integration and `AppState::from_parts(...)` to inject Fakes in unit tests.

---

## 3. Layer and Module Structure

```text
recompilerr-server/
├── Cargo.toml / Cargo.lock           # Rust manifest (placeholder version, never edited)
├── CHANGELOG.md                      # History up to the switch to GitHub Releases (frozen)
├── Dockerfile                        # Multi-stage: rust:bookworm + shader tools -> debian:bookworm-slim + toolchains + OpenCode CLI v2
├── export-docker.sh / .command       # Builds linux/amd64 and exports .tar.gz (version from the git tag)
├── tools/
│   └── try-start.py                  # `recompilerr-try-start` in the image: starts a finished game in a virtual display
├── migrations/
│   ├── 001_initial.sql               # Initial SQLite schema (WAL + foreign keys, auto-migrated on startup)
│   ├── 002_recomp_jobs.sql           # Pending build jobs, recovered on startup
│   ├── 003_stalled_builds.sql        # Last output of a build that prints nothing
│   ├── 004_recomp_job_targets.sql    # Platforms requested for each job
│   ├── 005_build_activity.sql        # Start and last output of a running build
│   ├── 006_last_search.sql           # Date of the last project search of each game
│   ├── 007_platform_repos_and_attribution.sql # Per-platform repo assignments and upstream metadata cache
│   ├── 008_api_tokens.sql            # Admin-bound API tokens (SHA-256 hash, expiration, revocation)
│   ├── 009_user_ai_settings.sql      # Per-user AI credentials and job requester tracking
│   ├── 010_game_candidates.sql       # Projects found for each game
│   └── 011_game_disk_usage.sql       # Disk used by the builds of each game, to estimate the next one
├── src/
│   ├── main.rs                       # Entrypoint: server, or the commands build-worker, build-job and egress-proxy
│   ├── lib.rs                        # Re-exports for integration and unit tests
│   ├── config.rs                     # ServerConfig from environment variables + subdirectory creation
│   ├── seed.rs                       # Optional seed (RECOMPILERR_DEMO_SEED=true, disabled by default)
│   ├── di/
│   │   └── app_state.rs              # Single dependency container
│   ├── data/
│   │   ├── local/database.rs         # SQLite pool with WAL, busy_timeout and sqlx::migrate!
│   │   ├── local/old_content.rs      # Erases removed and replaced secrets from the database files
│   │   ├── model/                    # 1 struct/enum per file (snake_case, serde + utoipa); build_metrics.rs: live CPU use, never stored
│   │   └── repo/                     # Traits (*_repository.rs) + SQLx implementations (*_repository_impl.rs)
│   ├── api/
│   │   ├── router.rs                 # /api/v1/* routing, CORS, body limits and OpenAPI 3.1 (ApiDoc)
│   │   ├── auth_middleware.rs        # AuthUser and AdminUser extractors (JWT, rcp_ API tokens, optional unauth fallback)
│   │   ├── mcp/
│   │   │   └── mcp_handler.rs        # Streamable HTTP MCP JSON-RPC 2.0 server (/api/v1/mcp)
│   │   ├── client/                   # Client address of a request, behind the trusted proxies
│   │   │   ├── client_address.rs     # ClientAddress extractor
│   │   │   ├── trusted_proxies.rs    # Believes X-Real-IP only from the configured proxies
│   │   │   ├── trusted_proxy.rs      # One address, network or host name of RECOMPILERR_TRUSTED_PROXIES
│   │   │   └── host_resolver.rs      # HostResolver trait (system_host_resolver.rs: real implementation)
│   │   ├── downloads/                # Short-lived links to download builds and logs, in memory
│   │   │   ├── download_links.rs     # Tickets: creates them, and finds the ones that have not expired
│   │   │   ├── byte_range.rs         # Range, If-Range and If-Match of a request
│   │   │   ├── build_source.rs       # The package of a build, local or in the cloud: its version, and a part of it
│   │   │   ├── download_target.rs    # The only file that a link opens
│   │   │   └── download_access.rs    # DownloadAccess extractor: the session, or a link
│   │   ├── login/                    # Limit of failed logins, in memory
│   │   │   ├── login_throttle.rs     # Counters by address and by address + username
│   │   │   ├── login_counter.rs      # Failures and current delay of one of them
│   │   │   ├── login_limits.rs       # Limits and delays (RECOMPILERR_LOGIN_*)
│   │   │   ├── login_attempt.rs      # Admitted login, counted as a failure until it succeeds
│   │   │   └── login_rejection.rs    # Refused login and its wait
│   │   ├── error.rs                  # ApiError -> uniform JSON { error, code, params }, and the status of each code
│   │   ├── optional_json.rs          # Extractor for a JSON body that can be left out
│   │   ├── typed_secret.rs           # Reads a secret of a request, which can be the text of the saved one
│   │   ├── error_responses.rs        # Adds that answer to every operation of the OpenAPI schema
│   │   └── handlers/                 # Thin handlers per resource (auth, users, api_tokens, consoles, games, upload, downloads, settings, events)
│   ├── engine/
│   │   ├── ai/
│   │   │   ├── ai_provider.rs        # AiProvider trait (list_models, get_usage, test_connection, discover_project, diagnose_error)
│   │   │   ├── opencode_provider.rs  # Real integration with OpenCode CLI v2, GitHub, awesome-switch-recomp and OpenCode Go quotas
│   │   │   └── discovery_service.rs  # Discovery orchestration, database updates and SSE events
│   │   ├── builder/
│   │   │   ├── process_tree.rs       # Stops a build command with every process it started
│   │   │   ├── build_runner.rs       # BuildRunner trait + LocalSubprocessRunner + DockerRunner + choice of the runner
│   │   │   ├── container_cpu_sampler.rs # CPU use of a DockerRunner container, from `docker stats`
│   │   │   ├── work_cleaner.rs       # Cleanup of work folders after each job and on startup
│   │   │   ├── build_refusal.rs      # Prefixes with which the build agent refuses a project, and their prompt rule
│   │   │   ├── out_of_memory.rs      # What the user reads when the system kills a process of a build
│   │   │   ├── system_data_check.rs  # Last answer of the build agent: which data of the console is missing in the finished game
│   │   │   ├── staged_files.rs       # Safe reading of the output folder of a build
│   │   │   ├── system_libraries.rs   # Libraries of a Linux package that the system loads too (use-libraries.sh: chooses the copy when the game starts)
│   │   │   └── portable_packager.rs  # Streaming .zip packaging + recompilerr-saves/ protection
│   │   ├── console/
│   │   │   ├── console_adapter.rs    # ConsoleAdapter trait (ROM inspection and key validation)
│   │   │   ├── console_registry.rs   # Extensible console registry, and the warning for a dump of another console
│   │   │   ├── console_detector.rs   # Console of a ROM, from the names in its archive (the only rule for it)
│   │   │   ├── console_evidence.rs   # Which console the texts of a repository are about
│   │   │   ├── rom_intake.rs         # Whether an archive becomes a game, and of which console: uploads and imports
│   │   │   ├── dump_match.rs         # How sure an adapter is that a dump is for its console
│   │   │   ├── firmware_archive.rs   # Checks of a firmware `.zip`, and search for raw copies of it in the output of a build
│   │   │   ├── firmware_store.rs     # Firmware of each console: saves, replaces and deletes it
│   │   │   ├── build_keys.rs         # Copy of the keys that a build gets, without the lines that no tool can use
│   │   │   ├── switch_key_lines.rs   # Which lines of a `.keys` file of a Switch those are
│   │   │   ├── key_line.rs           # What a build gets of a line: all, without its comment, or nothing
│   │   │   ├── switch_firmware_keys.rs # Whether the saved keys of a Switch open its firmware
│   │   │   ├── switch_keys.rs        # Which keys the `.keys` files of a Switch have, without their values
│   │   │   └── switch_adapter.rs     # Nintendo Switch implementation (TitleID, .zip, prod.keys)
│   │   ├── cover/
│   │   │   ├── cover_fetcher.rs      # Automatic cover art download without API keys (Nintendo EU -> Wikipedia)
│   │   │   └── cover_store.rs        # Cover files: saves a new one and deletes the one it replaces
│   │   ├── worker/                   # Isolated builds (Linux)
│   │   │   ├── worker_runner.rs      # Server side: one container run per job, checks all that it says
│   │   │   ├── worker_session.rs     # Connection of the server with one container run
│   │   │   ├── worker_layout.rs      # Folders of /worker, their owners and permissions
│   │   │   ├── model_gateway.rs      # Adds the OpenCode token to the requests of a build
│   │   │   ├── gateway_usage.rs      # Count of those requests, logged when the job ends
│   │   │   ├── supervisor.rs         # `build-worker` command: PID 1 of the worker container
│   │   │   ├── memory_watch.rs       # Whether a build that lost a process for lack of memory is stopped (pure)
│   │   │   ├── build_job.rs          # `build-job` command: a build, as a child of the supervisor
│   │   │   ├── egress_proxy.rs       # `egress-proxy` command: only way out to the internet
│   │   │   ├── public_address.rs     # Which addresses the proxy accepts
│   │   │   └── ...                   # Messages, sockets and timings
│   │   ├── cloud/
│   │   │   ├── cloud_storage_provider.rs # CloudStorageProvider trait (files of a provider) and CloudCredentials, typed per provider
│   │   │   ├── cloud_oauth_provider.rs # CloudOAuthProvider: sign-in, only for the providers with OAuth
│   │   │   ├── cloud_storage_registry.rs # The providers, and the credentials of the active one
│   │   │   ├── cloud_path.rs         # `cloud://<provider>/<file>` references
│   │   │   ├── google_drive_*.rs     # Google Drive and its credentials
│   │   │   └── webdav/               # WebDAV: connects, tests and lists an account, and stores, reads and deletes ROMs, builds and exports
│   │   │       ├── webdav_provider.rs    # WebdavProvider: what the API can ask for
│   │   │       ├── connection_test.rs    # Tries all that a storage needs, in a folder that it always deletes
│   │   │       ├── webdav_storage.rs     # WebdavStorage: files of Recompilerr in an account, with their safety rules
│   │   │       ├── storage_path.rs       # StoragePath: a file that Recompilerr can write or delete
│   │   │       ├── account_path.rs       # AccountPath: anything in the account, only to read it
│   │   │       ├── webdav_client.rs      # The requests of the protocol, and what each answer means
│   │   │       ├── nextcloud_upload.rs   # Upload of a large file in parts, with the protocol of Nextcloud
│   │   │       ├── webdav_download.rs    # Download that goes on after a cut
│   │   │       ├── remote_zip.rs         # Reads the list of files of a ZIP without downloading it
│   │   │       └── ...                   # Credentials, timeouts, errors and the XML of the server
│   │   ├── storage/
│   │   │   ├── storage_scope.rs      # Storage of a game (local, or a cloud provider) and the active one
│   │   │   ├── active_games.rs       # The games of the active storage: lists, counts and lookups by ID
│   │   │   ├── storage_gate.rs       # Keeps the storage mode unchanged while something works in it
│   │   │   ├── storage_switch.rs     # Saves the settings that can change the storage mode
│   │   │   ├── cloud_folder.rs       # Folders of the server in the cloud provider
│   │   │   ├── webdav_files.rs      # WebdavFiles: stores new ROMs, builds and exports in WebDAV
│   │   │   ├── build_uses.rs         # BuildUses: exports and deletions of the same build never run at once
│   │   │   ├── cloud_builds.rs       # CloudBuilds: stores the packages of the builds in any cloud
│   │   │   ├── cloud_packages.rs     # CloudPackages: finished packages, from the end of the build to their place in the cloud
│   │   │   ├── cloud_imports.rs      # CloudImports: the running imports, and how the last ones ended
│   │   │   ├── cloud_exports.rs      # CloudExports: the exports to WebDAV that run and the last ones that ended, in memory
│   │   │   └── cloud_deletions.rs    # CloudDeletions: deletes files of the cloud, and tries again what failed
│   │   ├── space/                    # Disk space of builds, uploads and imports
│   │   │   ├── space_manager.rs      # Reserves space, and deletes idle caches to make room
│   │   │   ├── space_ledger.rs       # Who has or waits for space (only numbers)
│   │   │   ├── space_watch.rs        # Free space during builds: deletes idle caches, then stops a build
│   │   │   ├── disk_reservation.rs   # Space of a task, until it is dropped
│   │   │   ├── upload_space.rs       # Space of a file that arrives little by little
│   │   │   ├── build_needs.rs        # What a build writes in each step (build_estimate.rs: its size)
│   │   │   ├── cache_sizes.rs        # Size of the cache of each game, read only when a build changes it
│   │   │   ├── disk_meter.rs         # DiskMeter trait (system_disk_meter.rs: real implementation)
│   │   │   └── ...                   # Places, plans, holders and refusals
│   │   └── scheduler/
│   │       ├── build_cancellation.rs # Cancellation of queued and running builds
│   │       ├── build_deletion.rs     # Deletion of one build: what refuses it, its file, and what its game shows
│   │       ├── running_job.rs        # A job taken from the queue, with its cancellation
│   │       ├── build_progress_writer.rs # Sends every progress update over SSE, about one database write per second
│   │       ├── candidate_fallback.rs # New project for each platform whose project was refused by the build agent
│   │       ├── waiting_uploads.rs    # Retries of the uploads, and what the games show meanwhile
│   │       ├── job_space.rs          # Disk space that a job needs, and what is shown while it waits
│   │       ├── job_game.rs           # A job's copy of its game, saved without undoing the changes of others
│   │       └── recomp_scheduler.rs   # Build queue, CPU limits, quiet hours and periodic scanning
│   └── util/
│       ├── app_logger.rs             # Structured logging with tracing
│       ├── clock.rs                  # Clock trait for tests (system_clock.rs: real implementation)
│       ├── cpu_count.rs              # CpuCountProvider trait for dynamic host/cgroup CPU core detection
│       ├── cpu_usage.rs              # CPU time of a cgroup or of processes, `docker stats` parser and core math
│       ├── memory_usage.rs           # Memory limit and out-of-memory kills of a cgroup
│       ├── secret.rs                 # Secret: a token or password that Debug does not show
│       ├── nup_header.rs             # Title IDs in the header of a .nup file
│       ├── nca_header.rs             # Which key opens an NCA, from its encrypted header
│       ├── limited_reader.rs         # A reader that stops after some bytes, for hostile files
│       ├── outside_text.rs           # Limits for the texts of others, such as the ones of a repository
│       ├── password_worker.rs        # Runs Argon2 outside the async threads, two at a time
│       ├── prompt_input.rs           # Gives a prompt to an AI CLI through its standard input
│       ├── crypto.rs                 # Argon2id, JWT HS256, token masking, jwt.secret
│       ├── file_storage.rs           # Streaming SHA-256 and real disk statistics (sysinfo)
│       ├── gigabytes.rs              # Sizes in messages
│       ├── system_cpu_count.rs       # Production CpuCountProvider (live available_parallelism)
│       ├── terminal_text.rs          # Output of a command without terminal codes, for logs and errors
│       └── upload_connection.rs      # How long the HTTP clients let a cloud server take nothing of an upload
└── tests/
    ├── fakes/                        # In-memory implementations of repositories, AiProvider and BuildRunner
    ├── isolation/                    # Hostile projects against the real docker-compose.yml (run.py, needs Docker)
    ├── out_of_memory_tests.rs        # Builds that lose a process for lack of memory: warning, stop and errors
    ├── cloud_credentials_tests.rs    # Connections stored by earlier versions, providers without OAuth, and secrets in errors and Debug
    ├── cloud_deletion_tests.rs       # Files of the cloud that are deleted, that wait after a failure, and that are never deleted
    ├── cpu_cores_tests.rs            # Dynamic CPU core refresh, clamping (REST + MCP), SSE and taskset clamping tests
    ├── delete_build_tests.rs         # Deletion of one build: storages, what stays, what refuses it, and the automatic update
    ├── download_link_tests.rs        # Links to download builds and logs: file, user and time
    ├── request_log_tests.rs          # What the log says about a request, alone in its process because of the cache of `tracing`
    ├── download_resume_tests.rs      # Downloads that go on after a cut: parts, changed files, Google Drive, WebDAV and how long links last
    ├── error_code_tests.rs           # Code, status and values of the API errors, and their documentation
    ├── gdrive_oauth_broker_tests.rs  # One-click Google Drive broker OAuth, token refresh, Picker session, and BYOC fallback tests
    ├── space_*_tests.rs              # Disk space of the manager, the queue and the uploads, on disks in memory
    ├── storage_mode_tests.rs         # Isolation and change of the storage mode, over HTTP with a fake cloud
    ├── webdav/                       # The WebDAV client against Nextcloud, Apache and rclone (run.py, needs Docker)
    ├── webdav_servers_tests.rs       # The tests that run.py runs, ignored without it
    ├── webdav_connection_tests.rs    # WebDAV as a provider over HTTP: connection test, saved connections, storages and browsing
    ├── webdav_rom_tests.rs           # ROMs in WebDAV over HTTP: uploads, encryption, ZIP password, and what a failure or a restart leaves
    ├── webdav_build_tests.rs         # Builds of games in WebDAV: ROM, packages, downloads, old builds and restarts
    ├── system_libraries_tests.rs     # Libraries of Linux packages: where they go, and which copy a real program gets
    ├── build_keys_tests.rs           # The copy of the keys that a build gets: what is left out, what stays, and when it is deleted
    ├── nca_header_tests.rs           # Header of NCA files, and the decryption against the vectors of the standard
    ├── firmware_keys_tests.rs        # Whether the keys open the firmware: API, build log, and damaged or hostile files
    ├── firmware_keys_log_tests.rs    # That no key is in the logs, alone in its process
    ├── nup_header_tests.rs           # Header of .nup files, also hostile ones and inside a .zip
    ├── rom_intake_tests.rs           # Console of each upload and import, and archives without a game
    ├── webdav_import_tests.rs        # Imports from WebDAV over HTTP: copy or download, long ones, and what a failure or a restart leaves
    ├── webdav_export_tests.rs        # Exports of builds to WebDAV over HTTP: copy or upload, long ones, and what a failure or a restart leaves
    ├── webdav_tests.rs               # WebDAV client and storage, against a local server that also fails on purpose
    ├── webdav_memory_tests.rs        # A large upload and download never are in memory (Linux)
    ├── unit_tests.rs                 # Pure unit tests and scheduler tests with Fakes
    └── api_tests.rs                  # End-to-end HTTP tests against the Axum Router + temporary SQLite
```

---

## 4. Data Flow and Rules per Subsystem

### 4.1 API, Security and RBAC (`src/api/`)
- Every endpoint lives under `/api/v1/*` and must be registered in `ApiDoc` (`src/api/router.rs`) to keep `/api/v1/openapi.json` up to date.
- **Strict RBAC:**
  - `AdminUser`: user management, global settings, OpenCode/models/quotas, ROM uploads, console keys and firmware, game editing/deletion, build cancellation (`POST /api/v1/games/:id/cancel`), deletion of one build (`DELETE /api/v1/games/:id/builds/:build_id`), retry and discard of pending uploads (`/api/v1/games/:id/pending-uploads*`), and full build logs (`/api/v1/games/:id/build-logs*`). Game search and recompilation remain `AdminUser` in `global` mode, and are also allowed for `AuthUser` in `per_user` mode using strictly their own configured key (responses stay redacted for `USER`; cancel and full logs intentionally remain `ADMIN`-only because logs contain technical output/server paths and cancel stops the whole game slot including merged or scheduled jobs).
  - `AuthUser`: catalog reads, server status, portable build downloads and SSE.
  - **Mandatory redaction for `USER`:** never expose `strategy`, technical `logs`, tokens, server folders or the cloud account to regular users (use `Game::redact_for_user()` and `ServerStatus::redact_for_user()`).
- **OpenAPI & i18n:** `/api/v1/i18n/languages` and `/api/v1/i18n/{code}` are public endpoints that discover available interface languages from valid `<lang>.json` files inside `RECOMPILERR_LOCALES_DIR` (defaulting to `<DATA_DIR>/i18n` when custom JSON files exist, otherwise `./i18n`). Keep `recompilerr-server/i18n/{en,es}.json` in sync with `recompilerr-web/src/i18n/{en,es}.json` (enforced by CI).
- **Errors (`data/model/error_code.rs`):** clients translate errors by their `code`, so each case that a user can tell apart has its own `ErrorCode`. The category is the HTTP status, and `status_of` in `error.rs` gives each code a single one. Never rename or reuse a code. Keep `error` in English, for clients that do not know the code. Values of the message go in `params` with `with(...)`, and their names in the documentation of `ErrorCode`, which the OpenAPI schema shows: never a secret, a token, a path of the server or an internal error. Code outside `src/api/` returns a `CodedError` when its error has a specific code. An `internal_error` is written to the log, because clients can hide its text.
- **Saved secrets in answers:** `mask_password` for what a person chooses, and `mask_key` for keys and tokens of other services. A request field for one needs `deserialize_with = "typed_secret"`, so that the text of an answer is never saved.
- **Passwords:** hash and check them only through `AppState::password_worker`, never with `hash_password` or `verify_password` in a handler: Argon2 would block an async thread.
- **Login limit (`login/`):** `LoginThrottle::begin` counts an attempt before its password is checked; call `succeed` or `abandon` to take it back. Answer the same for unknown usernames, and give it the username as the database compares it. Never evict a counter that has not expired: it would let an attacker remove their own penalty.
- **Download links (`downloads/`):** a browser cannot send a header with a download, so the client asks for a link with a `POST` to the path of the file and opens it. Its ticket is only in memory, for one user and one file, and for 5 minutes, which count for the start of a download. It can be used again in that time, because download managers repeat and split the request. Handlers of files use `DownloadAccess`, which reads the user again, and must compare `link_target` with the requested file and check the role. Never write a ticket to a log: the span of the requests has only the path.
- **Resumed downloads:** a build can be asked for in parts, so that a cut download goes on. Never join two contents: the `ETag` is of the exact file (`BuildSource`), Chromium sends it in `If-Range` and Firefox in `If-Match`, and a `Range` that does not say its content only gets a part if the build is known and is still what the link sent first. A link that started to send a build lasts while it has a connection and `RESUME_LIFETIME` more, up to `MAX_LINK_LIFETIME`. After all the bytes were sent it only has `LINK_LIFETIME` left, because the last ones can still be lost. A restart of the server ends the links, and then both browsers drop what they had: the download starts from zero. A cloud provider allows parts with `file_version`, which needs a strong identifier of the content that is known without downloading it. Without one the file is only sent whole, with `Accept-Ranges: none`.
- **Client address:** get it from the `ClientAddress` extractor, never from a header. The Docker image trusts the host name `recompilerr-web`, the service name of the compose files.
- **Removed secrets (`data/local/old_content.rs`):** they must not stay in the database files. A write that removes or replaces a secret calls `SecretChange::begin` before it and `finish` after it, and a new table with such secrets is added to `REWRITE_SECRET_TABLES`.
- **Persisted settings compatibility:** in `SettingsRepositoryImpl::PersistedSettings`, every new field must carry `#[serde(default = "...")]` so that updating the container does not break SQLite databases from earlier versions.

### 4.2 AI Engine and OpenCode (`src/engine/ai/`)
- Always invoke OpenCode CLI v2 with **`--standalone`** (avoids collisions with the managed service port `49374`) and with isolated `XDG_{DATA,CONFIG,CACHE,STATE}_HOME` directories under `<WORK_DIR>/.opencode/`.
- Give a prompt to an AI CLI only through its standard input (`prompt_input.rs`), never as an argument: Linux refuses an argument over 128 KiB, and every user can read it.
- Every text of others in a prompt (repositories, catalog, build log) goes through `outside_text.rs` with a limit of its own, also when it is stored: a repository can have a description of 230 KB.
- Read the output of every AI CLI with `command_text` (`terminal_text.rs`): it has terminal codes, and its errors end in the log of the game.
- Pass both `OPENCODE_API_KEY` and `OPENCODE_GO_API_KEY` to transparently support OpenCode Zen and OpenCode Go accounts.
- **Strict discovery:** combine `awesome-switch-recomp` + smart GitHub searches + OpenCode evaluation. The deterministic filter (`text_matches_game`) must never produce false positives from generic franchise words (e.g. do not confuse *Mario Kart World* with *Mario Kart 8 Deluxe* or *Super Mario Party Jamboree*).
- **Console of a project (`console_evidence.rs`):** the deterministic filter rejects projects of another console, and decompilations that only rebuild the console binary, with a `Skipped` line in the log of the game. A port that does not name its console is not rejected: it ranks below the ones that do (`CandidateMeta::unsure_console`) and gets a `compatibility_note`. Add the signs of a new console to `SIGNS`.
- **Reuse between platforms:** the AI evaluates every platform before the deterministic filter runs. For a platform without an answer, `SiblingEvaluations` reuses what does not depend on the platform: the projects that the AI listed for another one, and its `rejected` list. A project that the AI did not mention is not rejected.
- **Change of console:** `PATCH /api/v1/games/:id` with `console_id` moves a game that is not working (`game_busy`). `Game::forget_projects` clears everything that searches and builds found out about projects: add there any new field of that kind. The builds, the ROM and a title ID from the dump stay.
- **Verdicts per platform:** a project can be feasible for one platform and not for another. Decide with `ProjectCandidate::verdict_for(target_os)`; `feasible` and `discarded_reason` only summarize `platform_verdicts`.
- **Incomplete searches:** if a source or the AI failed, the result is `inconclusive`. What it finds is used, but a platform for which it finds no buildable project keeps its earlier viable one. Mark every new source that can fail.
- **Nothing found:** a complete search that finds nothing removes the earlier candidates, except the refused ones (see 4.3). A game without builds also loses its project; one with builds keeps it, for its downloads and the next build. A job searches again if none of its platforms has a project.
- **`no_project_found`:** the periodic check looks for a project of the games in this status, and of the `failed` ones without builds or a project (see below). `Game::settle_status` gives it to every game without builds or a project whose last search ended (`last_search_at`), so a cancelled or interrupted job does not lose it. A game that was never searched is `uncompiled`.
- **`failed` without a project:** a search that fails as a whole does not set `last_search_at`, which is only for searches that ended. The periodic check tries again (`Game::is_failed_without_project`) once per interval, counted from `updated_at`, which every attempt sets. Never save such a game periodically without a real change: it would delay the next attempt. Its `error_diagnosis` stays stored while a job or a search works on it (`Game::has_failure_to_keep`), so that `Game::settle_status` can show it as failed again after a cancellation or a restart. A game that failed with a known project, also one that cannot be built here, is not searched again.
- **Models and quotas:**
  - `GET /api/v1/settings/opencode-models` runs `opencode models --standalone` with a curated fallback.
  - `GET /api/v1/settings/opencode-usage` queries in parallel the OpenCode Go API (`https://opencode.ai/inference/go/v1/usage`, falling back to `/zen/go/v1/usage`) for the 5h/weekly/monthly windows, and `opencode stats --standalone --all --cost --json` for the server's local usage.

### 4.3 Build Engine and Packaging (`src/engine/builder/`)
- **Choice of the runner:** `create_build_runner("auto")` uses `WorkerRunner` if `RECOMPILERR_WORKER_DIR` is set, else `DockerRunner` if `/var/run/docker.sock` exists, else `LocalSubprocessRunner` (with `nice` + `ionice` for low priority and `taskset` to honor `cpu_assigned`). With a worker, never fall back to a runner without isolation: the job waits in the queue or fails.
- **Isolated builds (`src/engine/worker/`, see [`SECURITY.md`](../SECURITY.md)):** the code of a build is hostile, and so is everything that the worker container sends or writes.
  - The container runs one job and ends. Its supervisor must be PID 1, so that a build cannot stop it: do not start it through `tini`.
  - The server listens and the worker connects. The server opens the folder of a game only when the previous container is dead, which it knows from a lock that the kernel releases.
  - Only root writes outside the folder of the game. Anything else that the user of the worker can write must be empty in each run.
  - Limit the size of all that comes from the worker, redact it, and read files only through `staged_files.rs` after the build is dead.
  - Never send a secret to the worker. `ModelGateway` adds the OpenCode token in the server.
  - Run `tests/isolation/run.py` after changing this folder, the Dockerfile or `docker-compose.yml`, and add a check to `hostile/probe.py` for each new way out that you close.
- **Credentials:** builds run third-party code. Never pass the GitHub token or `RECOMPILERR_JWT_SECRET` to them (see `apply_build_env` and [`SECURITY.md`](../SECURITY.md)).
- **Project build flags:** builds follow the project's own compiler, optimization level and LTO settings on every platform. Never force them from prompts, environment variables or fallback commands. The agent lowers the level only for a single file that fails or takes too long, and logs a `BUILD_FLAGS_CHANGED:` line with the reason.
- **No fixed build timeout:** static recompilation can take hours. `configured_build_timeout()` returns `None` by default (a cap only applies if `RECOMPILERR_BUILD_TIMEOUT_SECS > 0`).
- **Stalled builds:** a build without output for `RECOMPILERR_BUILD_STALL_WARNING_SECS` (15 min by default) sets `stalled_since` in the game and logs a warning. It is never stopped automatically, except after an out-of-memory kill in the build worker (see below).
- **Out of memory (`memory_watch.rs`):** the kernel kills one process of a build, and the others can wait for it for ever. The supervisor compares `oom_kill` of the cgroup with its value at the start of the job, and adds a warning to the log. It stops the build only after `RECOMPILERR_OOM_STALL_SECS` (10 min by default) without any output and almost no CPU use (an average below 0.05 cores over 60 s: an idle agent has short bursts, so never judge one sample), because the agent can recover with fewer jobs. Never stop it for silence alone, or if the CPU use is not known.
  - The error of such a build is shown as it is, without a diagnosis of the AI. Any other error keeps its text, with the memory cause at its end: `clean_error` keeps both ends.
  - The agent and the tools get the limit (`BuildRequest::memory_limit_mb`), which only `build_job.rs` knows.
- **Build output:** `output_level.rs` sets the level from the text, never from the stream. The agent prints phase markers (`build_phase.rs`) that set the progress; without them the progress is `indeterminate`. The progress of a target never goes back. Tool output is stored as `detail` (`JobLog::output`) and is the first thing dropped from the 500 lines of a game; use `JobLog::now` for the main steps.
- **CPU telemetry (`build_metrics`):** a runner sends `BuildMetrics` through `BuildRequest::metrics_tx`, about every 2 s, and the scheduler forwards it as the SSE event `build_metrics`, only to administrators. It is never stored, and it does not count as build output (see stalled builds). Create it with `BuildMetrics::from_cores` or `from_milli_cores`, which clamp it to the assigned cores, and send it with `try_send`: telemetry never blocks or fails a build, and its sampler ends with its command. Sample where the build runs: `LocalSubprocessRunner` reads the process tree of each command (Linux only), `WorkerRunner` receives the cgroup use that the supervisor measures (untrusted: clamped and rate-limited), `DockerRunner` asks `docker stats` for its container (never sample the `docker` client), and the simulated pipeline makes up values.
- **Complete build log (`build_log.rs`, `build_log_store.rs`):** `<DATA_DIR>/logs/builds/<game>/<log>/`, one per job, at most 24 MiB (its start and its end are kept) and 10 per game. It is removed with the game and with the builds of its job. Only administrators can read it. All tool output goes through `BuildLog::write`, which removes the known tokens and keys; add any new secret to `start_full_log`. Hide before you cut: half of a key looks like something else. A runner that does not write through it must use `BuildLog::redact` for its live log and its errors, and the worker sends whole lines because only the server knows the values.
- **Cancellation:** `POST /api/v1/games/:id/cancel` drops the job future (`run_build_job`) at any `await`. It cancels the running build and the request that waits for it. The game leaves its working status first, then the processes stop, and then the work folder is cleaned and unlocked. Work that must reach its end runs in its own task with `RunningJob::hold()`. A `spawn_blocking` closure keeps running after the job is cancelled: give it the hold, and a `RemoveOnDrop` for the files it leaves, so that they are deleted before the hold is released. Run every build command through `execute_logged_command`, so that `ProcessTree` can stop all its processes. This works only on Linux: elsewhere, only the main process is stopped.
- **Docker containers:** each server labels its build containers with the ID in `<DATA_DIR>/server.id` and removes the ones left over at startup, before any build resumes (`docker_containers.rs`). Never remove containers by name pattern or image: other servers can share the same Docker. A build creates its container and then starts it (`docker create`, `docker start --attach`), and removes it by its exact name if it does not end well. Never interrupt `docker create`: the daemon can create the container after its client is gone, so a cancellation waits for it. Pull the image before, where it can be interrupted.
- **Server status:** call `RecompScheduler::broadcast_server_status` after every change of the queue or of the running jobs, once per change: calls made while one is being sent share the next one. A job that leaves the queue is sent before it starts.
- **Refused projects (`build_refusal.rs`, `candidate_fallback.rs`):** the build agent refuses a project with a prefix. A job whose failures are all refusals does not ask the AI for a diagnosis.
  - `BUILD_BLOCKED:` (this platform cannot build it here): the platform moves to its next viable candidate, at most `MAX_CANDIDATE_FALLBACKS` projects per platform in a job, and only that platform is built again. The others keep their project.
  - `INCOMPATIBLE:` (another game or console): the same fallback, but the verdict gets the source `build`, which also holds for later commits and over a new verdict of the AI, until an admin selects the project. Searches that do not list the project keep it in `candidates`, only with its refusals (`keep_refused_candidates`, at most `MAX_REMEMBERED_REFUSALS`). A platform that reaches the limit gets its next candidate, which the next build tries before any search. One without another candidate loses the project and gets `search_pending` in its `platform_repos` entry.
  - `search_pending`: the next job that a user asks for and that includes the platform searches once, only for the platforms with this mark (`run_discovery_for_platforms`), and the others keep their project. If no platform of the job has a project, that search is for all of them, also the ones without the mark. Any search that covers the platform removes the mark, also if it finds nothing. One that fails or is `inconclusive` keeps it, and only another job or search of a user tries again: never start it from an automatic job. A platform without a project and without the mark is only searched in a job in which no platform has one, by hand or in the periodic check, because each search spends the quota of the AI.
  - A refusal and the new project of its platform are saved at once (`save_refusal`), and not after the other platforms: a cancelled job saves nothing more.
  - The refusals (in `candidates`) and `search_pending` (in `platform_repos`) are about the console of the game: whatever changes it must empty both lists.
  - `WRONG_DUMP:` (right project, but it needs another version of the dump): no fallback, because another project can need the same version. The game keeps its project and shows the reason.
  - `BUILD_BLOCKED: SYSTEM_DATA:` (the game cannot start without data of the console, and it is missing or the keys do not open it): no fallback either, because the project works once an administrator uploads it. It fails the build even if the agent ends well and leaves an executable. `SYSTEM_DATA_MISSING:` is only a warning: the game starts, but something does not work (see "Last answer about system data").
  - `BUILD_BLOCKED: DOES_NOT_START:` (the finished game has a fault that it would have on every computer, see "Start check"): the same fallback as `BUILD_BLOCKED:`, but it also fails the build if the agent ends well and leaves an executable.
  - `INCOMPATIBLE:`, `WRONG_DUMP:` and `SYSTEM_DATA:` hold for every platform, so a job does not run the agent again for the same project.
- **Start check (`start_check_prompt`, `tools/try-start.py`):** the agent starts each finished Linux and Steam Deck package in a virtual display (Xvfb, with Vulkan and OpenGL on the CPU), reads its log and corrects what fails. The helper only says what happened. Whether that is a fault is for the agent, because a good game can refuse a CPU device, be too slow or wait for the player: then it prints `START_NOT_CHECKED:`, which is a warning, and the build goes on. Do not add checks to the server that read the log of a game or the colors of its screen. The helper runs inside the build, with its limits, its isolation and its cancellation, and must leave no process and no new file in the package. Windows packages cannot be started: the prompt only asks to check their DLLs.
- **Last answer about system data (`system_data_check.rs`):** a finished build always says in its log what is known about the data of the console that the game needs. The last task of the prompt, before the phase markers, asks the agent for one line: `SYSTEM_DATA_MISSING: <reason>` (a warning) or `SYSTEM_DATA_NONE: <code>`. Nothing here ever fails a build.
  - The code is new in each build, so that a file with that line, which the agent prints, does not count as its answer. In API mode only the text of the agent counts, never what its tools print.
  - Without an answer the runner adds a warning of its own, also if a firmware is configured, with another text: what the server knows about its keys (all there, one missing, or not known). A build without an agent (a detected recipe) gets the same warning, which says that no agent checked it. `DockerRunner` only runs the command of the project and says nothing.
  - With a firmware configured, an agent whose project can use system data must try to extract it before it chooses a mode without it, also if the data is optional. `SYSTEM_DATA_MISSING:` then also says what happened: the keys do not open the firmware, the firmware does not have the data, or another reason, such as a project that advises against it. `system_data_prompt` says what to do, and `SystemDataCheck::prompt` what to tell the user (`BUILD_BLOCKED: SYSTEM_DATA:` uses the same reasons): do not repeat it in both. Both use the result of the server about the keys (`BuildRequest::firmware_keys`). With `match`, a tool that says that the keys are wrong is most likely the problem itself, so the agent looks there and never asks the user for other keys only because of it. With `mismatch`, it uses what it can open and names the missing key. The image has no tool that opens a firmware, so the agent gets or builds one in `RECOMPILERR_CACHE_DIR`.
  - An answer must survive the limits of the log: `BuildOutputReader` and `execute_logged_command` drop raw output before the main steps.
  - Keep every mandatory last task of the agent in this place. A rule in the middle of the prompt is easily forgotten.
- **Console firmware (`firmware_store.rs`, `firmware_archive.rs`):** optional, one `.zip` per console in `<DATA_DIR>/firmware/<console>/`, without anything in the database. Never trust the archive, and never unpack it in the server. A build gets it read-only in `RECOMPILERR_FIRMWARE_PATH` (with the build worker, a copy in `input/<job>/`) and unpacks it in `tmp/`. A package with the archive or one of its system files as they are is never ready, and `work_cleaner.rs` deletes them from the caches. No project declares in a standard way which system data it needs, so the server only knows what the agent says: do not add checks for the scripts of one project. Never download firmware or say where to find it.
- **Keys of a build (`build_keys.rs`, `switch_key_lines.rs`):** a job gets a copy of the keys in `rom/keys/`, which is deleted with the ROM copy, and the build worker copies that one. It does not have the lines of a Switch `.keys` file with a value that no tool can use (a known name whose value is not hexadecimal or has another length), because some tools stop at the first one and then look as if the keys were wrong. A comment after a good value is cut for the same reason, and the key stays (the check of the firmware counts it too). The job log has the names of what was left out, never a value.
  - Never leave out a good line: names that are not known, revisions that hactool does not read, comments, other files and other consoles stay byte for byte. Add a name only with its length and its revisions from the source of a public tool.
  - The uploaded files never change. The redactor of the log and the check of the firmware read those.
- **Keys that do not open the firmware (`switch_firmware_keys.rs`):** `ConsoleInfo::firmware_keys` looks in the `.keys` files for the key that each header of the firmware needs, only by its name: a wrong value is not noticed. It is `match` (every header has its key), `mismatch` (with the name of the newest missing key, and of the newest master key if it is older) or `unknown`, and it is only a warning: it never refuses an upload or a build. A build writes it once in its log before the agent starts. It is checked once per job, so that all its builds, also in the build worker, know the same.
  - It is calculated each time and never stored, so that it is right after either file changes. It reads 1 KiB of each NCA, with limits of bytes and time.
  - Anything that cannot be compared is `unknown`, never an error: no `header_key`, a damaged file, or a console without a public format (`check_firmware_keys` of its adapter). `match` needs every header, because one that was not read could need another key.
  - No value of a key, not even a part, goes to a log, an error, `Debug` or an answer. Names such as `master_key_0a` can.
- **Incremental cache:** when retrying the same repository, do not delete `repo_dir`; run `git fetch --depth 1` + `git reset --hard FETCH_HEAD`, keeping `.o` objects, `build/`, `target/` and downloaded toolchains.
- **Work folder (`<WORK_DIR>/<game>/`, see `work_cleaner.rs`):** `repos/` (`repos/<owner--repo>/`) and `cache/` (`RECOMPILERR_CACHE_DIR`) survive a job; `tmp/` (`RECOMPILERR_TMP_DIR`), `rom/` (temporary copies of the ROM and the keys), `staged-*` and anything else are deleted when it ends, however it ends, and on startup if the server stopped halfway. Legacy `repo/` checkouts are automatically migrated to `repos/<owner--repo>/` (clearing stale `CMakeCache.txt` files) when their origin URL can be read safely from `.git/config` in pure Rust without running `git` or following symlinks, or deleted when `repos/` already holds that target or is non-empty without an origin URL; `repo/` is kept only when no origin URL is present and `repos/` is absent or empty (for `repo_url: None` compatibility). Folders from older versions that hold a compiler cache stay in place. Known game formats are also deleted from `repos/`, legacy `repo/` and the caches unless git tracks them. Use or clean this folder only while holding its lock (`WorkLocks`), and never delete in it with other code. Builds control everything in it: do not create files there after a build has run, follow its links or run git with its configuration. Folders in `<WORK_DIR>` without a game in the database are not touched.
- **Clean log streaming:** read `stdout` and `stderr` concurrently in separate Tokio tasks, strip ANSI escape codes (`strip_ansi_codes`) and bound the history in RAM and SQLite (max. 500 lines).
- **Grouped progress writes:** save build progress and logs through `BuildProgressWriter`, never with one database write per line. Save status changes right away.
- **Strict honesty rule:** when `simulate == false`, **never** package dummy/stub executables. `verify_staged_portable_output` checks for a real PE executable (`MZ`, >= 1024 bytes) for Windows, and `package_portable_zip(..., allow_stub_fallback = false)` fails cleanly if there are no real artifacts.
- **`recompilerr-saves/` portable standard:**
  - The OpenCode prompt requires redirecting game saves/settings to `<exe_dir>/recompilerr-saves/` (by patching the source code or through a lightweight `.exe` launcher built with `mingw-w64`).
  - `portable_packager.rs` **always excludes any `recompilerr-saves/` file or folder** when creating the `.zip` (streaming `std::io::copy` + `.large_file(true)`), guaranteeing that extracting an update on top never overwrites the user's saves.
  - The files of a build get mode 0755 if executable (by their bit or their content) and 0644 otherwise. Never copy their mode into the `.zip`: it depends on the umask of the server and of the build.
  - Read the output folder of a build (`staged-*`) only through `staged_files.rs`. A link is packaged as the content it leads to, and one that leads outside the folder fails the build. Links to missing files, loops, pipes and other special files are left out with a line in the job log.
- **Libraries of Linux packages (`system_libraries.rs`):** the graphics drivers of the system run inside the process of the game, which has only one library with each name. So an old `libstdc++` in the package breaks every driver of a newer distribution, with `LD_LIBRARY_PATH` and with an RPATH.
  - While packaging, for Linux and Steam Deck, the libraries that the system loads too (`SHARED_WITH_SYSTEM`) go to `recompilerr-fallback/<library>/`, and the start script gets a line that reads `use-libraries.sh`. It asks the loader of the system, and adds a copy of the package only if the system has none or an older one than the game needs. Never leave these libraries out, and never put them back in `lib/`.
  - Add to that list only libraries that keep their interface between versions: a changed copy, which only works with its game, must stay in `lib/`.
  - The C library is always the one of the system, unless the package starts with its own loader.
  - This repairs the package and never fails the build. Nothing changes in `staged-*`, so a check that starts the game from that folder does not test it.
  - `use-libraries.sh` runs on the computer of the user: only POSIX `sh`, and an error must let the game start.

### 4.4 Automatic Cover Art (`src/engine/cover/`)
- Cascading download without API keys: **official Nintendo Europe** (preferring vertical `500×809` packshots, then official `500×500` art) → **Wikipedia REST API**.
- Verifies real magic bytes (JPEG/PNG/WebP) before writing to `<DATA_DIR>/covers/`.
- Runs automatically in the background when games are uploaded (`complete_upload`), when renaming a game without cover art, as a backfill on server startup (`spawn_backfill_missing_covers`), and on demand via `POST /api/v1/games/:id/cover/fetch`. It never overwrites existing cover art unless explicitly requested (`overwrite_existing = true`).
- Always add a `?v=<unix_ts>` cache-busting query to `cover_url`.

### 4.5 Multi-Console Extensibility (`src/engine/console/`)
- To add a new console (e.g. N64 or Xbox 360): create `<console>_adapter.rs` implementing `ConsoleAdapter` (with `match_dump` if its dumps can be told apart; `DumpMatch::Hint` is only enough for a warning), register it in `ConsoleRegistry::new_default()`, and extend the `CoverFetcher` sources if applicable. No HTTP handler needs console-specific changes.
- **Header of a `.nup` (`util/nup_header.rs`):** its title IDs count as if they were in the names of the archive (`ZipInspectSummary::nup_title_ids`). Only the start of each file is read, with limits that do not depend on what the file says, also from WebDAV. A header that cannot be read is never an error: only the names count then. The web app only sends names to `/consoles/detect`, so that answer does not have the headers.
- **Dump of another console:** the warning (`other_console_warning`) works only for a Switch 2 dump added as Switch. Nothing tells a dump of the first Switch from a Switch 2 one, so the other way around there is none. A `.nup` next to a `0100` title ID is not a sign: both consoles have such files.

### 4.6 Storage Modes (`src/engine/storage/`)
- The server works with one storage at a time: the local disk, or the active cloud provider. `StorageScope` is the only code that decides where a game belongs (from its ROM path) and which storage is active. Never compare `storage_backend` or parse a cloud URI for that elsewhere.
- **New ROMs:** every way to add one goes through `RomIntake::new` before it copies or stores the file. It refuses an archive only if all its files are certainly something else (`has_game`), never because the console is not known. A console that the user chose is always accepted, and a contradiction is only a warning.
- **New games:** store one with `new_game::save`, which never replaces another game. Its ID can change until then, so nothing else may depend on it before: take the path of a local ROM with `claim_rom_path`, and find the file of a game by its `rom_path`, never by its ID.
- **Games of the other storage are hidden, never changed.** Handlers and background tasks get games through `ActiveGames` (`list`, `require`), so that a hidden ID answers 404 like an unknown one. Use `GameRepository` directly only for a game already checked, or for what concerns every storage (unique IDs, leftover folders), and say why in a comment.
- The builds of a game are stored where its ROM is.
- **Change of mode:** save any setting that can change the active storage through `StorageSwitch::update_settings`. It answers 409 while a job is queued or running, a ROM is being uploaded, or a search, import, export, cover search, cancellation or deletion runs. An upload without activity for 10 minutes does not block it, and can be completed only in the mode it started in.
- An operation that depends on the mode enters `StorageGate`, and only then reads the settings or calls `ActiveGames::require`. This includes every write to a game. Keep the entry until the last write, or a `StorageWork` if it takes long. Read the body of the request before. Take the gate before any other lock and never enter it twice in the same task.
- Change settings with `SettingsRepository::update_settings`, which reads and writes them in one step. Saving a copy read before can undo the change of another request.
- **Cloud providers (`src/engine/cloud/`):** each one has its own variant of `CloudCredentials`, which `CloudStorageRegistry::credentials_for` creates from `CloudConfig`. Keep passwords and tokens in `Secret`, and never in the text of an error. `CloudConfig` is both the REST contract and what the database stores: a new secret there needs its own key in `SettingsRepositoryImpl`, and must be added to `CloudConfig::secrets()`, which the build logs redact. A provider with OAuth also implements `CloudOAuthProvider` and returns itself in `oauth()`; handlers must accept `None`. Upload to Google Drive with `CloudFolder::publish`, a ROM to WebDAV with `WebdavFiles`, and a build to either with `CloudBuilds`.
- **Uploads of builds:** the package of a build for the cloud goes through `CloudPackages`. It has a row in `cloud_packages` and its file in `uploads/pending_<id>/` before the upload starts, and loses both only once its build is in the library. So a failure, a restart or a locked database repeats an upload, and never a build. Each attempt after the first one uploads to a new folder, because `CloudDeletions` can delete what an earlier one left at any moment. `store` and `discard` can run at once, and the `changing` lock decides which one wins: hold it (`hold_library`) to list the builds of a game and delete them. An upload can also end while a job works on its game, so every save of a job adds the builds that it does not know (`show_ended_uploads`). A job stores the platforms that it still has to build as soon as a package is kept.
- **Deletion of one build:** `RecompScheduler::delete_build` answers `game_busy` while its game is searched, queued or built, because a job stores its own copy of what is built. A job that already saved its result and only cleans up does not count, but a cancelled one does until its end. It answers `build_in_use` while the build is exported: whatever reads the file of a build for long and cannot be cut must hold a `BuildUse` (`build_uses.read`) and look for the build again after it gets it. A download holds nothing: a local one keeps its open file, and one of the cloud can fail. `GameRepository::delete_build` deletes the row, chooses the new current build and changes the game in one transaction. `Game::deleted_builds` keeps the version of the project whose build was deleted, so that the automatic update (`needs_automatic_update`, `targets_to_update_automatically`) does not build it again until the project has a newer commit. What an administrator asks for ignores it.
- **Deletions:** delete a file of the cloud only through `CloudDeletions`, never with `CloudStorageProvider::delete_file`. It never deletes one that a game or a build uses. A deletion that fails stays in the `cloud_deletions` table and is tried again after 1, 5, 15, 30 and then every 60 minutes, always with that check, and only while its storage is the connected one. The files of a game or of a build that an administrator deletes are written there before anything changes, so that a restart in the middle does not leave them. The game leaves the database before its files are deleted, because that can take minutes: the answer waits for them only 3 seconds. Nothing goes to that table when the retention deletes a build or an upload works. A file of WebDAV is written there before it exists (`expect`), and stays until its game is in the database (`keep_rom`): if the server stops in between, the next start deletes it. Then, or after a copy without an answer (`delete_unfinished`), it looks again for 12 hours, because Nextcloud goes on with a copy without its client, and says until its end that the file does not exist.
- **Connections:** Google Drive and WebDAV keep theirs while the other one is active. Change the provider only with `CloudConfig::activate`. The database stores Google Drive as the active one and `is_webdav_active` apart: an earlier version cannot read an unknown provider, and would replace all the settings with the default ones.
- **WebDAV (`src/engine/cloud/webdav/`):** the account also has files of the user, and a disk that is not mounted looks like an empty folder.
  - Only a `StoragePath`, which is always inside the folder of Recompilerr, can be written or deleted. An `AccountPath` is only read, also as the source of a `COPY`. Never add a way to make a `StoragePath` from an address or a path of the account.
  - `.recompilerr/storage-id` identifies the storage. `WebdavStorage` checks it before it writes, and before it takes a missing file for a deleted one. Never create it again by itself in a storage that was used. Before a new storage, always ask if the database has games in any WebDAV storage (`MissingStorageId::Ask`): the empty folder can be theirs, with another address. An administrator can only restore the ID in a folder that has at least one ROM that the database knows for it (`WebdavStorage::has_any_rom`), whatever its address is. Compare the size only without encryption: `rom_size_bytes` is the one before it.
  - Known limit: two servers that connect for the first time to the same empty folder at the same moment can get different IDs, and one of them then answers `cloud_storage_mismatch`.
  - A file gets its final name with `MOVE` and `Overwrite: F`, once its size is right on the server. Without that header, the server deletes what is in the destination. Apache checks the destination and then moves, so two moves at once can both work: never give the same name to two uploads. The name of a ROM ends in random characters (`StorageRoot::new_rom`) and is never used again, so a deletion that waits cannot reach the file of another game.
  - A file of the library (ROMs and builds) goes to the trash of Nextcloud when it is deleted, because it is the last chance to recover it. What never was in the library skips it (`TrashUse::Skip`, the `X-NC-Skip-Trashbin` header): temporary files, uploads that failed and the folder of the connection test. The header is only sent to an address with `/remote.php/`. In other servers, a deletion is final.
  - A `DELETE` can take as long as a copy: Nextcloud copies the file to its trash if that is on another disk, or if another account shares the folder. It goes on when the client leaves, and answers 423 to another deletion meanwhile. The limit of any request that can move the content of a file must be `WebdavTimeouts::finish`, which has a margin of 5 times over the slowest copy that was measured. `LONGEST_WORK` in `cloud_deletions.rs` must stay longer than it.
  - **Imports (`webdav_import.rs`):** the source is only read. `FakeWebdavServer::protect` finds any request that could change it. A `COPY` is only right if the source is still the same afterwards. Without encryption, never download the file unless the server refuses the `COPY`, and reserve disk space only for a download.
  - An import runs in its own task, because it can take longer than what a proxy waits. `CloudImports` joins two requests for the same file of the same storage, and keeps the game of an import whose client left for the next request (1 hour). `cloud_imports` has the last 50, and `CloudImports::recover` says after a restart how each one ended.
  - **Exports (`webdav_export.rs`):** a build goes to `downloads/<new ID>/<name>`, with the same code as an import (`webdav_transfer.rs`): a `COPY`, or a download only to add the ZIP password or if the server refuses the `COPY`. An export never takes the password away. Any user can export, and sees only their own exports in `GET /api/v1/cloud/exports`; an administrator sees all.
  - `CloudExports` is only in memory: after a restart the list is empty, and `CloudDeletions` deletes what an export left. Two requests for the same build join while it runs; after its end, another request makes a second file, as in Google Drive, unless the result was never delivered: then a request of the same user within 1 hour gets that one.
  - An export belongs to nobody: it stays when its build or its game is deleted, as in Google Drive. So it must leave `cloud_deletions` with `release`, whose error is the error of the export: no game or build in the database would protect the file.
  - The temporary names of a file come from its final one, so that a deletion after a restart finds all of them. In Nextcloud and rclone a copy has the date of its source: before you delete an old temporary file, look whether something in `cloud_deletions` uses it.
  - Files have no password unless `WebdavConfig::encrypt_files` is on, and changing it only affects new ones. `Game::rom_encrypted` and `BuildArtifact::encrypted` say what each file has: never guess it from the setting. `StorageSwitch` refuses to change the ZIP password while a ROM or a build of any WebDAV storage needs it, also one that is not connected now, or while a build runs.
  - A build has its own folder, `builds/<game>/<build>/`, which is deleted with it if it is empty. So has an export that failed. Never delete the one of the game: a `DELETE` of a folder takes all that it has, and a new build could be getting into it.
  - Many servers limit the size of an upload (1 GiB in Nextcloud and Apache by default), but not of a `COPY`. `check_upload_size` asks before the client sends its file. Some proxies hide the answer, so the upload must still accept that error.
  - When a request that changes files ends with an error or without an answer, look at the files before anything else (`Outcome::Unclear`), and never upload again by itself. A proxy can answer 504 while the server still works. Reads and `MKCOL` can be repeated. The only upload that starts again, once and with another temporary name (`StorageRoot::temporaries_of`), is one whose connection was cut before all of it was sent (`Outcome::Cut`). An answer never starts it again, also not a 429 or a 502. A small file can be in the buffers of the connection and count as sent: if it is cut, it does not start again.
  - **Parts (`nextcloud_upload.rs`):** a file larger than `PART_BYTES` goes to Nextcloud in parts, which it joins into the temporary file. From there it is an upload like the others, and who calls `publish` does not know it. Only the address and the answer to the first `MKCOL` say whether a server takes parts, so any other one gets a single `PUT`. After that `MKCOL`, a 404 means that the folder of the parts is gone: it is an error, and never starts a single `PUT`. A part without an answer is sent again alone, up to 5 times, because it replaces what there was. One that was refused is not. The join is not repeated: it is checked as a `COPY`.
  - The folder of the parts is outside the folder of Recompilerr, among the ones of the other programs of the user, and Nextcloud does not list them. So `PartsFolder` is the only thing outside a `StoragePath` that can be written or deleted, its name starts with `recompilerr-`, and it comes from the temporary name of the file. Never make one from an address or a name of the server.
  - A server that reads nothing for minutes is not gone: it can be waiting for its disk. By default, `reqwest` tells the kernel to cut it after 30 seconds (`TCP_USER_TIMEOUT`). Create the client of a cloud provider with `with_send_limit`, and do not make `WebdavTimeouts::idle`, `metadata` or `finish_base` shorter.
  - Join two parts of a file only if `FileVersion` says that they are of the same content: by the ETag, or else by the date. The same size is not enough.
  - Do not follow redirects, and keep the address, the user and the answer of the server out of the errors.
  - Each request can take half a second on Nextcloud: a test counts those of an upload.
  - The connection test has a step for each thing that the server needs. Add one if the client starts to use something else of the protocol.
  - The saved password is only for the scheme, host, port and user that it was typed for.
  - Run `tests/webdav/run.py` after changing this folder. If a real server does something that `FakeWebdavServer` does not, add it there with a test.
- **Google Drive OAuth modes (`CloudOAuthMode`):** supports both `broker` (one-click sign-in via stateless `RECOMPILERR_GDRIVE_OAUTH_BROKER_URL` requesting the non-restricted `drive.file` scope, with sealed handoff redemption, one-time CSRF `state` consumption in `AppState::cloud_oauth_states`, broker token refresh, and admin-only `POST /api/v1/cloud/picker-session` returning short-lived access tokens for Google Picker without exposing `refresh_token`) and `custom` (BYOC Google Cloud credentials, default for backwards compatibility with existing databases). Setting `RECOMPILERR_GDRIVE_OAUTH_BROKER_URL=""` disables broker mode completely.

### 4.7 Disk Space (`src/engine/space/`)
- **Reserve before writing.** Whatever writes something big to the disks of the server asks `SpaceManager::reserve` first, and keeps the `DiskReservation` until its files are deleted or in their final place. Tell it what is already written with `set_written`, or those bytes count twice. For a file that already exists and goes away later, such as a package that waits for its upload, use `hold_existing`. The holder (`SpaceHolder`) is what an administrator reads in the log of a build that waits.
- **Only build caches are deleted**, from the least recently used game, always with its `WorkLock` and through `work_cleaner` and `BuildRunner::remove_game`. Never a folder in use, and never data of the user. Nothing is deleted if it would not be enough. A folder with less than `NO_CACHE_BYTES` on a disk is not a cache there: use `IdleCache::bytes_on`.
- **Wait or fail:** a request is refused for good only if it does not fit once everything else has ended (`RefusalReason::NeverFits`). A size that is only a guess never fails a build: the job tries it with a warning in its log. Such a job waits only for what can change the result (`is_worth_waiting`): a running build, a cache in use, a job that goes first, or files that free what is missing or at least a tenth of its size.
- **Waiting jobs** stay in the queue, and keep their space from the jobs behind them and from new uploads. A job that needs nothing on the short disk goes ahead.
- **A disk without a measure never stops anything.** `DiskMeter::volume` returns `None` and the disk is left out.
- **Reading a folder is slow** (caches reach 12 GB, with many files). Use `CacheSizes`, never walk a cache in a loop or in an async thread. The watch uses only the free space. It reads the folder of a build when its disk has lost 512 MB since the last read, or after 5 minutes, but never spends more than 1/20 of the time on it. A low measure lowers the stored size only half of the way.
- **The watch covers every disk that a running build uses**, also the ones of the server when the build worker has its own. As a last resort it stops a build, only if that frees space on the low disk: finished packages stay, so they do not count. A build that writes a big file outside its folder (a copy of the ROM, a package) uses `start_file`, so that the watch knows its size and can stop it. Drop the result before telling the size with `set_written`. Uploads and imports are not watched: they reserve the size of their file, and a larger one has to ask again.
- **Lock order:** the storage gate or the `WorkLock` of the game that asks, then `planning`, then other `WorkLock`s only with `try_lock`. Never reserve space with the queue locked. A job can be cancelled or requested again meanwhile: use the result only if its `revision` is still in the queue.
- Tests use `FakeDiskMeter`, never the free space of the machine. `ServerConfig::for_temp_dir` does not measure disks.

---

## 5. Dockerfile, Versioning, Changelog and Tests

### 5.1 Dockerfile and Layer Cache
- The final image (`debian:bookworm-slim`) includes C/C++ compilers (`clang`, `lld`, `cmake`, `ninja`, `mingw-w64`), a **Rust toolchain + `x86_64-pc-windows-gnu` target**, archive utilities (`unzip`, `zip`, `p7zip-full`, `jq`, `git`) and **OpenCode CLI v2**.
- **Pinned OpenCode CLI:** `OPENCODE_VERSION`, `OPENCODE_SHA256_AMD64`, and `OPENCODE_SHA256_ARM64` download the exact `anomalyco/opencode` GitHub Release tarball (`opencode-linux-x64-baseline.tar.gz` on `amd64` so hosts/VMs without AVX2 stay supported, and `opencode-linux-arm64.tar.gz` on `arm64`), verify its SHA-256 checksum, and assert `opencode --version` at build time. Keep these `ARG`s and the OpenCode `RUN` layer **after** `apt-get` and `rustup` (so CLI bumps reuse the heavy compiler cache) and **before** `COPY --link` / `ARG APP_VERSION` (so server releases reuse the OpenCode layer). Never revert to an unpinned `curl | bash` installer.
- **Shader tools (`graphics` stage):** shaderc, glslang, SPIRV-Tools and the Vulkan headers and loader are built from pinned commits and installed in `/usr/local`, where compilers, `pkg-config`, CMake and the dynamic linker look first. The ones of Debian 12 do not know extensions that current projects use, and a game that compiles its shaders while it runs then draws nothing. Do not add the packages of Debian for them (`libshaderc-dev`, `glslang-dev`, `spirv-tools`, `libvulkan-dev`), and do not take binaries of a newer distribution: their glibc would break the games on older systems. To update, change `shaderc` to a new release together with the commits of glslang and SPIRV-* in its `DEPS` file, and the Vulkan ones to the same `vulkan-sdk-*` tag. `tests/isolation/normal/shaders` checks that projects find them.
- **Virtual display:** `xvfb` and the software drivers of Mesa. Mesa comes from `bookworm-backports`, which uses the same glibc, because the usual one of Debian 12 is of 2022 and lacks Vulkan 1.4. If you change that list, check that `apt-get` does not remove `libsdl2-dev`: it does when `libgbm-dev` and `libdrm-dev` are not of the same version as their libraries. `tests/isolation/normal/start` tries games that work and that fail.
- **Cache rule:** in the runtime stage, keep `ARG APP_VERSION` and `LABEL` **after** the heavy layers (`apt-get`, `rustup`, pinned `opencode` install) so version changes do not invalidate the toolchain cache.
- **Rust toolchain updates:** the `builder` stage pins a versioned `rust:<x.y.z>-bookworm` tag (tracked weekly by Dependabot's `docker` rule), while the `runtime` stage pins an explicit `ARG RUST_VERSION` and fails the Docker build if `rustc --version` does not match. Keep `ARG RUST_VERSION` after the `apt-get` layer so bumping Rust does not reinstall system packages. CI (`ci-server.yml` / `release-server.yml`) continues using `toolchain: stable` so upcoming compiler or Clippy regressions are surfaced early.
- **Debian `apt` package refreshes & vulnerability scans:** the `runtime` stage runs `apt-get update && apt-get upgrade -y` before installing build toolchains. Normal pushes and PRs reuse the cached `runtime` layers from `cache-from: type=gha,scope=server` so changes in `src/` never reinstall toolchains. Every Monday at 04:00 UTC, `release-server.yml` runs a scheduled refresh on `develop` with `pull: true` and `no-cache-filters: runtime`, rebuilding the `runtime` stage with fresh Debian security updates, updating `:next` and refreshing the shared Buildx cache. Published stable `X.Y.Z` images stay immutable and receive fixes in the next release. Each release build also runs a non-blocking Trivy `HIGH,CRITICAL` scan to surface actionable CVEs.
- **Init process:** `tini` is PID 1 and starts the server (not in the build worker, see 4.3). It collects the build processes that lose their parent, which would otherwise stay as zombies. Keep it in the `ENTRYPOINT`.
- **Dependency layer:** the builder stage first compiles the dependencies against an empty crate, so changes in `src/` or `migrations/` do not compile them again. Keep the `touch src/lib.rs src/main.rs` before the real build: without it Cargo can keep the empty crate. If you add a `build.rs`, a workspace member or another target, add it to both steps.
- **Binary layer:** `COPY --link` of the binary must stay the last step that changes files in the runtime stage. A `RUN` or a plain `COPY` after it makes every build download the runtime layers.

### 5.2 Versioning
- The version comes from the `server-vX.Y.Z` git tag and reaches the build through the `APP_VERSION` build argument. Never edit the placeholder in `Cargo.toml` or bump versions in a PR.
- Release notes live in GitHub Releases, generated from PR titles. `CHANGELOG.md` is frozen: do not add entries.
- `./export-docker.sh` builds a local image and saves it to `dist-docker/` (excluded from Git).

### 5.3 Mandatory Validation Before Delivering Changes
```bash
cargo clippy --all-targets -- -D warnings && cargo test
```
- **0 warnings** in Clippy and **100% passing tests** (unit tests with Fakes + API integration).
- Every new pure helper (parsers, filters, normalizers, packaging) must have a unit test in `tests/unit_tests.rs`.
- **Tests need no internet:** `ServerConfig::for_temp_dir` turns `online_lookups` off (covers and details of projects). To test code that makes requests, use a local server. The CI fails if a test makes a real web request; `python3 tests/network_guard.py cargo test` does the same here.
- Every new endpoint must be covered in `tests/api_tests.rs` and exposed in `/api/v1/openapi.json`.
