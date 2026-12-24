[0.0.10]
> Security: updated `zip` to 9.x, `jsonwebtoken` to 10.x (AWS-LC backend) and `sqlx` to 0.9, which also drops the unused `rsa` crate from `Cargo.lock`. Existing sessions, databases and encrypted `.zip` files keep working
> Security: `RECOMPILERR_DEMO_SEED` no longer creates accounts with built-in passwords; it now requires `RECOMPILERR_DEMO_PASSWORD`
> Added regression tests for AES-256 and ZipCrypto archives and for JWT validation

[0.0.9]
> Security: build processes, which run third-party code, no longer receive the GitHub token or inherit `GITHUB_TOKEN` or `RECOMPILERR_JWT_SECRET` from the server
> Removed Tinfoil as a cover art source; Nintendo Europe and Wikipedia remain
> All API messages, build logs and generated package instructions are now in English (`README.txt` / `README-SteamDeck.txt` replace `LEEME.txt` / `LEEME-SteamDeck.txt`)

[0.0.8]
> Full support for building and packaging native **generic Linux x86_64** (`-O3 -march=x86-64`, self-contained `.so` libraries + `patchelf` RPATH `$ORIGIN/lib` + `.sh` launcher) and **optimized Steam Deck** targets (AMD Zen 2 `-O3 -march=znver2 -mtune=znver2` / `target-cpu=znver2`, Vulkan RADV, Gamescope 1280×800 and a `-SteamDeck.sh` launcher ready to add to Steam)
> Unix executable permissions (`+x`) are preserved automatically when packaging `.zip` files, with strict verification of real 64-bit x86_64 ELF binaries
> Independent artifact history retention per target OS and support for partial success in multi-OS builds
> Native Linux graphics/audio build libraries (`libsdl2-dev`, `libvulkan-dev`, `libgl1-mesa-dev`, `libwayland-dev`, `libasound2-dev`, `patchelf`) preinstalled in the `Dockerfile`

[0.0.7]
> Modular cloud storage architecture (`CloudStorageProvider` + `CloudStorageRegistry`) with full Google Drive support (OAuth2, folder listing, resumable uploads in 8 MiB chunks and streaming downloads) and a foundation ready for Dropbox and OneDrive
> Direct transfer mode with Drive: import ROMs from Google Drive (`POST /api/v1/cloud/import-rom`) with a local copy, and export compiled builds straight to Drive (`POST /api/v1/games/:id/export-cloud`)
> Alternative primary cloud storage mode (`storage_backend = "cloud"`): ROMs and builds live only in Google Drive, with nothing kept on local disk except a temporary cache during builds
> Mandatory streaming AES-256 encryption for every `.zip` uploaded to or downloaded from the cloud, using the global password configured in Settings (with read support for AES-256 and ZipCrypto encrypted `.zip` files)

[0.0.6]
> Standardized portable saves in the `recompilerr-saves/` folder at the game root (OpenCode patches the save path at build time or wraps the game with a Windows launcher)
> The `.zip` packager automatically excludes `recompilerr-saves/`, so updates can be extracted on top without overwriting saves

[0.0.5]
> Automatic online cover art download (official Nintendo Europe, Tinfoil by base TitleID and Wikipedia) when uploading or renaming games, plus a backfill on server startup
> New `POST /api/v1/games/:id/cover/fetch` endpoint to find or refresh cover art on demand
> Reordered Dockerfile layers to cache toolchains and speed up future Docker builds

[0.0.4]
> New `GET /api/v1/settings/opencode-usage` endpoint with remaining OpenCode Go quotas (5h rolling window, weekly and monthly) and local OpenCode CLI statistics
> ANSI color codes are stripped automatically from build logs

[0.0.3]
> Removed the fixed 30-minute build timeout (no limit by default, optionally configurable with `RECOMPILERR_BUILD_TIMEOUT_SECS`)
> Incremental repository cache on retries (`git fetch/reset` keeps objects and build folders instead of deleting the workspace)
> Longer wait margins for triage, diagnosis and connection tests with reasoning models

[0.0.2]
> Real integration of OpenCode CLI v2 and build toolchains (Rust with `x86_64-pc-windows-gnu`, `mingw-w64`, `clang`, `cmake`, `ninja`) in the Docker image
> Multi-source discovery with `awesome-switch-recomp`, a strict anti-false-positive filter, concurrent stdout/stderr streaming, and streaming `.zip` packaging without fake stubs
> New OpenCode model selector persisted in settings, and a `GET /api/v1/settings/opencode-models` endpoint

[0.0.1]
> First working version of the Rust server (Axum + SQLite WAL + OpenAPI + SSE)
> JWT authentication with ADMIN/USER roles, chunked ROM uploads, initial Nintendo Switch support (`prod.keys`), CPU/quiet-hours scheduling and Docker export
