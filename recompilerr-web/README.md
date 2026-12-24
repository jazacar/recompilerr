# Recompilerr Web

Production TypeScript + React + Vite frontend for **Recompilerr**, the self-hosted static game recompilation server.

## Stack & Architecture

- **React 19 + TypeScript + Vite 6 + React Router 7**
- **Pragmatic Playbook architecture**: unidirectional `Screen -> ViewModel -> Repository -> ApiClient / EventStreamClient`, all-in-one models in `src/data/model/`, single DI container (`src/di/appContainer.ts`), 5-file theme system (`src/ui/theme/`), strictly 1 top-level element per file.
- **Design system**: dark-first semantic tokens (`light-dark()` + `color-scheme` + `@supports` fallback), `Space Grotesk` / `Plus Jakarta Sans` / `JetBrains Mono`, native `<dialog>` modals, native `[popover]` menus with CSS Anchor Positioning + fallbacks, `:user-invalid` accessible validation, and real resumable chunked multi-GB uploads.
- **Bilingual i18n**: Spanish (`es`) and English (`en`) with zero hardcoded UI strings.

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

## Docker (Guía para usuario final)

La imagen sirve la SPA compilada mediante **Nginx** y ya incluye en `nginx.conf` el proxy inverso de `/api/` (con soporte para subidas grandes por chunks y streaming SSE sin buffering) apuntando a `http://recompilerr-server:8080`.

### Despliegue recomendado junto a `recompilerr-server` (Docker Compose)

```yaml
services:
  recompilerr-server:
    image: ghcr.io/jazacar/recompilerr/server:latest
    container_name: recompilerr-server
    restart: unless-stopped
    volumes:
      - ./data:/data
      # Opcional: montar rutas personalizadas de entrada/salida
      # - /mnt/hdd/roms:/data/roms
      # - /mnt/ssd/builds:/data/builds

  recompilerr-web:
    image: ghcr.io/jazacar/recompilerr/web:latest
    container_name: recompilerr-web
    restart: unless-stopped
    depends_on:
      - recompilerr-server
    ports:
      - "3000:80" # Abre http://<ip-del-servidor>:3000
```

```bash
docker compose up -d
```

### Despliegue independiente (apuntando a un servidor externo)

Si el backend corre en otra máquina o dominio, pasa `VITE_API_BASE_URL` en el build:

```bash
docker build \
  --build-arg VITE_API_BASE_URL=https://api.mi-servidor.com \
  -t recompilerr-web:latest .

docker run -d --name recompilerr-web --restart unless-stopped -p 3000:80 recompilerr-web:latest
```

### Publicación automática en GitHub Container Registry (GHCR)

Cada vez que subas un tag `web-vX.Y.Z` (o `vX.Y.Z`) en el monorepo, GitHub Actions ejecuta `typecheck` + tests + build y publica automáticamente `ghcr.io/jazacar/recompilerr/web:X.Y.Z` y `:latest` (`linux/amd64`):

```bash
git tag web-v0.0.7 && git push origin web-v0.0.7
```

También puedes disparar la publicación manualmente desde **Actions → Web CI & Publish GHCR → Run workflow**.

### Versionado (`VERSION`) y exportación local en 1 clic / 1 comando

El equivalente a `build.gradle` en Web/Node es **`package.json`**, pero para máxima comodidad solo tienes que editar el fichero **`VERSION`** (formato `x.x.x`, ej. `1.0.0`) y ejecutar el exportador:

- **1 comando (terminal):** `./export-docker.sh` (o `npm run docker:export`)
- **1 clic (Finder en macOS):** doble clic en **`export-docker.command`**

El script valida el formato `x.x.x`, sincroniza automáticamente `package.json`, construye la imagen etiquetada `recompilerr-web:<version>` + `latest` para `linux/amd64` y genera el paquete portable en `./dist-docker/recompilerr-web-<version>-linux-amd64.tar.gz`.

```bash
# Exportar archivo .tar.gz para copiar a tu VM Linux (por defecto linux/amd64)
./export-docker.sh

# En tu VM, cargar el contenedor exportado:
docker load -i recompilerr-web-1.0.0-linux-amd64.tar.gz

# Opciones útiles:
./export-docker.sh --platform native              # Compilar para la arquitectura local
./export-docker.sh --push ghcr.io/<tu-usuario>    # Publicar directo en un registro Docker
./export-docker.sh --api-url https://api.midominio.com
./export-docker.sh --dry-run                      # Validar VERSION y ver comandos sin Docker
```
