# Recompilerr Web

Production TypeScript + React + Vite frontend for **Recompilerr**, the self-hosted static game recompilation server.

> Looking for the full project overview, UI screenshots, end-user guide, or Docker Compose setup? See the root [`README.md`](../README.md).

## Stack & Architecture

- **React 19 + TypeScript + Vite 6 + React Router 7**
- **Pragmatic Playbook architecture**: unidirectional `Screen -> ViewModel -> Repository -> ApiClient / EventStreamClient`, all-in-one models in `src/data/model/`, single DI container (`src/di/appContainer.ts`), 5-file theme system (`src/ui/theme/`), strictly 1 top-level element per file.
- **Design system**: dark-first semantic tokens (`light-dark()` + `color-scheme` + `@supports` fallback), `Space Grotesk` / `Plus Jakarta Sans` / `JetBrains Mono`, native `<dialog>` modals, native `[popover]` menus with CSS Anchor Positioning + fallbacks, `:user-invalid` accessible validation, and real resumable chunked multi-GB uploads.
- **Bilingual i18n**: English (`en`, default) and Spanish (`es`) with zero hardcoded UI strings.

## Development

```bash
npm install
npm run dev
```

By default, Vite proxies `/api` requests to `http://127.0.0.1:8080`. Set `VITE_API_BASE_URL` to point to a different backend origin when needed.

## Verification

```bash
npm run typecheck
npm test
npm run build
```

## Docker (End-user guide)

The image serves the compiled SPA with **Nginx**. Its `nginx.conf` already includes the `/api/` reverse proxy (with support for large chunked uploads and unbuffered SSE streaming) pointing to `http://recompilerr-server:8080`.

### Recommended deployment alongside `recompilerr-server` (Docker Compose)

```yaml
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
    environment:
      - RECOMPILERR_DATA_DIR=/data
      - RECOMPILERR_ROMS_DIR=/data/roms
      - RECOMPILERR_BUILDS_DIR=/data/builds
      - RECOMPILERR_WORK_DIR=/data/work

  recompilerr-web:
    image: ghcr.io/jazacar/recompilerr/web:latest
    container_name: recompilerr-web
    restart: unless-stopped
    depends_on:
      - recompilerr-server
    ports:
      - "3000:80" # Open http://<server-ip>:3000
```

```bash
docker compose up -d
```

### Standalone deployment (pointing to an external server)

If the backend runs on another machine or domain, pass `VITE_API_BASE_URL` at build time:

```bash
docker build \
  --build-arg VITE_API_BASE_URL=https://api.example.com \
  -t recompilerr-web:latest .

docker run -d --name recompilerr-web --restart unless-stopped -p 3000:80 recompilerr-web:latest
```

### Automatic publishing to GitHub Container Registry (GHCR)

GitHub Actions runs `typecheck` + tests + build and publishes `ghcr.io/jazacar/recompilerr/web` (`linux/amd64`):

| Trigger | Image tags |
|---|---|
| Merge to `develop` | `next` |
| `web-vX.Y.Z-rc.N` tag | `X.Y.Z-rc.N` |
| `web-vX.Y.Z` tag on `main` | `X.Y.Z` and `latest` |

See [Releases](../CONTRIBUTING.md#releases-maintainers) for the steps.

### Local export in 1 click / 1 command

- **1 command (terminal):** `./export-docker.sh` (or `npm run docker:export`)
- **1 click (Finder on macOS):** double-click **`export-docker.command`**

The script takes the version from the latest `web-v*` git tag (or from `--version`), builds the image tagged `recompilerr-web:<version>` + `latest` for `linux/amd64`, and writes the portable package to `./dist-docker/recompilerr-web-<version>-linux-amd64.tar.gz`.

```bash
# Export a .tar.gz file to copy to your Linux VM (linux/amd64 by default)
./export-docker.sh

# On your VM, load the exported image:
docker load -i recompilerr-web-1.0.0-linux-amd64.tar.gz

# Useful options:
./export-docker.sh --version 1.0.0                # Set the version by hand
./export-docker.sh --platform native              # Build for the local architecture
./export-docker.sh --push ghcr.io/<your-user>     # Publish directly to a Docker registry
./export-docker.sh --api-url https://api.example.com
./export-docker.sh --dry-run                      # Show the commands without running Docker
```
