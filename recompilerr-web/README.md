# Recompilerr Web

Production TypeScript + React + Vite frontend for **Recompilerr**, the self-hosted static game recompilation server.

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
      # Optional: mount custom input/output paths
      # - /mnt/hdd/roms:/data/roms
      # - /mnt/ssd/builds:/data/builds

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

Whenever you push a `web-vX.Y.Z` (or `vX.Y.Z`) tag to the monorepo, GitHub Actions runs `typecheck` + tests + build and automatically publishes `ghcr.io/jazacar/recompilerr/web:X.Y.Z` and `:latest` (`linux/amd64`):

```bash
git tag web-vX.Y.Z && git push origin web-vX.Y.Z
```

You can also publish manually from **Actions → Web Release (GHCR) → Run workflow**.

### Versioning (`VERSION`) and local export in 1 click / 1 command

The Web/Node equivalent of `build.gradle` is **`package.json`**, but for convenience you only need to edit the **`VERSION`** file (`x.x.x` format, e.g. `1.0.0`) and run the exporter:

- **1 command (terminal):** `./export-docker.sh` (or `npm run docker:export`)
- **1 click (Finder on macOS):** double-click **`export-docker.command`**

The script validates the `x.x.x` format, automatically syncs `package.json`, builds the image tagged `recompilerr-web:<version>` + `latest` for `linux/amd64`, and writes the portable package to `./dist-docker/recompilerr-web-<version>-linux-amd64.tar.gz`.

```bash
# Export a .tar.gz file to copy to your Linux VM (linux/amd64 by default)
./export-docker.sh

# On your VM, load the exported image:
docker load -i recompilerr-web-1.0.0-linux-amd64.tar.gz

# Useful options:
./export-docker.sh --platform native              # Build for the local architecture
./export-docker.sh --push ghcr.io/<your-user>     # Publish directly to a Docker registry
./export-docker.sh --api-url https://api.example.com
./export-docker.sh --dry-run                      # Validate VERSION and show commands without Docker
```
