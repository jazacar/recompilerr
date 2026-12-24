# recompilerr-server

Self-hosted Rust backend for **Recompilerr** — static recompilation server for console game dumps (Nintendo Switch V1, with pluggable console adapters for N64 and Xbox 360).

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
| `RECOMPILERR_BUILD_TIMEOUT_SECS` | `0` (sin límite) | Optional max build duration in seconds (`0` = no timeout) |
| `RECOMPILERR_OPENCODE_MODEL` | `opencode/big-pickle` | Default OpenCode CLI model for discovery, build orchestration, and diagnostics |
| `RECOMPILERR_SIMULATE_PIPELINE` | `false` | Fast simulated discovery/build producing genuine portable `.zip` packages |
| `RECOMPILERR_DEMO_SEED` | `false` | Seeds demo accounts & Switch catalog when database is empty |

## Quick Start

```bash
# Run locally with demo catalog & simulated pipeline
RECOMPILERR_DEMO_SEED=true RECOMPILERR_SIMULATE_PIPELINE=true cargo run

# Run full unit + HTTP integration test suite
cargo test
```

## Docker (Guía para usuario final)

La imagen es **autocontenida** (incluye el binario Rust, SQLite, **OpenCode CLI v2**, toolchain Rust con cross-compilación `x86_64-pc-windows-gnu` y compiladores C/C++ `clang`, `lld`, `cmake`, `ninja`, `mingw-w64`), sin necesidad de bases de datos externas.

### Opción 1 — Despliegue completo con Docker Compose (recomendado)

Levanta el servidor y la interfaz web (`recompilerr-web`) conectados entre sí:

```yaml
services:
  recompilerr-server:
    image: ghcr.io/jonsal3/recompilerr/server:latest
    container_name: recompilerr-server
    restart: unless-stopped
    volumes:
      - ./data:/data
      # Opcional: separar carpetas de entrada (ROMs raw) y salida (builds compiladas)
      # - /mnt/hdd/roms:/data/roms
      # - /mnt/ssd/builds:/data/builds
      # - /mnt/nvme/work:/data/work
      #
      # Opcional (aislamiento avanzado): ejecutar cada compilación en un contenedor efímero
      # - /var/run/docker.sock:/var/run/docker.sock
    environment:
      - RECOMPILERR_DATA_DIR=/data
      - RECOMPILERR_ROMS_DIR=/data/roms
      - RECOMPILERR_BUILDS_DIR=/data/builds
      - RECOMPILERR_WORK_DIR=/data/work

  recompilerr-web:
    image: ghcr.io/jonsal3/recompilerr/web:latest
    container_name: recompilerr-web
    restart: unless-stopped
    depends_on:
      - recompilerr-server
    ports:
      - "3000:80" # Interfaz web en http://<ip-del-servidor>:3000
```

Arranque:
```bash
docker compose up -d
```
En el primer acceso a `http://<ip-del-servidor>:3000` aparecerá el **asistente de configuración inicial** para crear el usuario administrador y conectar tu token de OpenCode.

### Opción 2 — Solo el servidor (headless / API para otros clientes)

```bash
# Modo simple (un único volumen para BD, ROMs y builds)
docker run -d \
  --name recompilerr-server \
  --restart unless-stopped \
  -p 8080:8080 \
  -v ./data:/data \
  recompilerr-server:latest

# Modo rutas personalizadas (ROMs en HDD y builds en SSD)
docker run -d \
  --name recompilerr-server \
  --restart unless-stopped \
  -p 8080:8080 \
  -v ./data:/data \
  -v /mnt/hdd/roms:/data/roms \
  -v /mnt/ssd/builds:/data/builds \
  recompilerr-server:latest
```

> **¿Qué ocurre si no se monta `/var/run/docker.sock`?**  
> El servidor cambia automáticamente a modo local (`LocalSubprocessRunner`), compilando en subprocesos aislados por carpeta temporal dentro del propio contenedor y respetando igualmente el límite de núcleos CPU configurado en Ajustes.

### Publicación automática en GitHub Container Registry (GHCR)

Cada vez que subas un tag `server-vX.Y.Z` (o `vX.Y.Z`) en el monorepo, GitHub Actions ejecuta `cargo clippy` + `cargo test` y publica automáticamente `ghcr.io/jonsal3/recompilerr/server:X.Y.Z` y `:latest` (`linux/amd64`):

```bash
git tag server-v0.0.9 && git push origin server-v0.0.9
```

También puedes disparar la publicación manualmente desde **Actions → Server CI & Publish GHCR → Run workflow**.

### Versionado (`VERSION`) y exportación local en 1 clic / 1 comando

El equivalente a `build.gradle` en Rust es **`Cargo.toml`**, pero para máxima comodidad solo tienes que editar el fichero **`VERSION`** (formato `x.x.x`, ej. `1.0.0`) y ejecutar el exportador:

- **1 comando (terminal):** `./export-docker.sh`
- **1 clic (Finder en macOS):** doble clic en **`export-docker.command`**

El script valida el formato `x.x.x`, sincroniza automáticamente `Cargo.toml` (y con ello la versión del binario y OpenAPI), construye la imagen etiquetada `recompilerr-server:<version>` + `latest` para `linux/amd64` y genera el paquete portable en `./dist-docker/recompilerr-server-<version>-linux-amd64.tar.gz`.

```bash
# Exportar archivo .tar.gz para copiar a tu VM Linux (por defecto linux/amd64)
./export-docker.sh

# En tu VM, cargar el contenedor exportado:
docker load -i recompilerr-server-1.0.0-linux-amd64.tar.gz

# Opciones útiles:
./export-docker.sh --platform native              # Compilar para la arquitectura local
./export-docker.sh --push ghcr.io/<tu-usuario>    # Publicar directo en un registro Docker
./export-docker.sh --dry-run                      # Validar VERSION y ver comandos sin Docker
```
