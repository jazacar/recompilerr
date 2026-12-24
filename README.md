# Recompilerr

[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)
[![Server CI](https://github.com/JonsaL3/recompilerr/actions/workflows/ci-server.yml/badge.svg)](https://github.com/JonsaL3/recompilerr/actions/workflows/ci-server.yml)
[![Web CI](https://github.com/JonsaL3/recompilerr/actions/workflows/ci-web.yml/badge.svg)](https://github.com/JonsaL3/recompilerr/actions/workflows/ci-web.yml)
[![Docker GHCR](https://img.shields.io/badge/GHCR-linux%2Famd64-2496ED?logo=docker&logoColor=white)](https://github.com/JonsaL3/recompilerr/pkgs/container/recompilerr%2Fserver)

**Self-hosted open-source static game recompilation orchestrator** built with **Rust (Axum + SQLite)**, **React 19 + TypeScript**, and **OpenCode AI**.

> **English summary:** Recompilerr is a self-hosted build manager and preservation tool that automates building community open-source static recompilation projects against **your own legally dumped backups**, honoring CPU core limits and quiet hours, and producing plug-and-play portable packages for **Windows x64**, **Linux x86_64**, and **Steam Deck (Zen 2 / SteamOS)** — with optional AES-256 encrypted Google Drive integration.

---

## Aviso Legal / Legal & Preservation Notice

- **Recompilerr es una herramienta 100% open-source de orquestación y compilación.** No incluye, aloja, distribuye, descarga ni enlaza a ROMs, archivos de juego con copyright, firmware ni claves criptográficas de ninguna consola.
- El usuario es el único responsable de aportar copias de seguridad (*backups*) y claves obtenidas legalmente de hardware y juegos de su propiedad.
- **Recompilerr is strictly a build automation & preservation orchestrator.** It does **not** ship, host, distribute, or link to copyrighted game files, firmware, or console decryption keys. Users must supply their own legally obtained backups and keys from hardware they own.
- Este proyecto es independiente y no está afiliado, patrocinado ni respaldado por Nintendo, Valve ni Microsoft.

---

## Estructura del monorepo

```text
recompilerr/
├── recompilerr-server/   # Backend en Rust (Axum + SQLite WAL + OpenAPI 3.1 + SSE + OpenCode CLI)
├── recompilerr-web/      # Frontend web desacoplado (React 19 + TypeScript + Vite + Nginx)
├── docker-compose.yml    # Despliegue listo para producción desde GHCR
├── LICENSE               # Licencia MIT (OSI-approved)
├── CONTRIBUTING.md       # Guía para contribuidores y nuevos adaptadores
├── SECURITY.md           # Política de seguridad y cifrado AES-256
└── .github/workflows/    # CI y publicación automática en ghcr.io por componente
```

> El frontend y el backend permanecen completamente desacoplados mediante REST `/api/v1/*` + SSE, listos para añadir futuros clientes nativos (como `recompilerr-android/`) o nuevos adaptadores de consola/nube en este mismo monorepo.

---

## Funcionalidades principales

- **Descubrimiento y compilación asistida por OpenCode AI**: búsqueda multi-fuente de repositorios open-source de recompilación, selector de modelo en vivo (OpenCode Zen / OpenCode Go / personalizado), medidor de cuotas (5h, semanal, mensual) y diagnóstico automático de errores.
- **Compilación multiplataforma real**:
  - **Windows x64**: cross-compilación portable `.exe` listo para doble clic.
  - **Linux x86_64 (Portable)**: compilación nativa `-O3 -march=x86-64`, librerías `.so` autocontenidas (`patchelf` `$ORIGIN/lib`) y lanzador `.sh` con permisos `+x`.
  - **Steam Deck (SteamOS · Zen 2)**: compilación optimizada `-O3 -march=znver2 -mtune=znver2` / `target-cpu=znver2`, Vulkan RADV + Gamescope 1280×800 y lanzador `-SteamDeck.sh` listo para **Añadir a Steam**.
- **Estándar portable de partidas (`recompilerr-saves/`)**: las partidas se guardan junto al ejecutable y nunca se sobrescriben al descomprimir actualizaciones encima.
- **Almacenamiento modular en la nube con cifrado obligatorio AES-256** (Google Drive incluido; extensible a Dropbox y OneDrive):
  - **Transferencia directa**: importa backups `.zip` desde Google Drive y envía builds portables directamente a Drive en `.zip` cifrado con tu contraseña global.
  - **Almacenamiento principal en la nube**: usa Google Drive como disco principal sin persistir archivos en el servidor local (solo caché temporal durante las compilaciones).
- **Control 24/7 y multiusuario (RBAC)**: límite de núcleos CPU, franjas silenciosas de no recompilación, carátulas automáticas desde internet, retención independiente por SO y roles `ADMIN` / `USER`.

---

## Despliegue rápido con Docker Compose (GHCR)

```bash
curl -O https://raw.githubusercontent.com/JonsaL3/recompilerr/main/docker-compose.yml
docker compose pull
docker compose up -d
```

Abre `http://<ip-del-servidor>:3000` para completar el asistente inicial (cuenta administrador + token de OpenCode).

### Imágenes publicadas en GitHub Container Registry

- Backend: `ghcr.io/jonsal3/recompilerr/server:latest`
- Frontend: `ghcr.io/jonsal3/recompilerr/web:latest`

---

## Desarrollo local

```bash
# 1. Backend (puerto 8080)
cd recompilerr-server
cargo clippy --all-targets -- -D warnings && cargo test
RECOMPILERR_SIMULATE_PIPELINE=true cargo run

# 2. Frontend (puerto 5173 con proxy a /api)
cd recompilerr-web
npm ci
npm run typecheck && npm test
npm run dev
```

---

## Publicación de versiones (GitHub Actions → GHCR)

Los workflows en `.github/workflows/` verifican y publican cada imagen de forma independiente:

```bash
# Publicar nueva versión del backend (lee recompilerr-server/VERSION o el tag)
git tag server-v0.0.9 && git push origin server-v0.0.9

# Publicar nueva versión del frontend
git tag web-v0.0.7 && git push origin web-v0.0.7

# Publicar ambos a la vez con un tag unificado
git tag v0.1.0 && git push origin v0.1.0
```

También puedes lanzar cualquiera de los dos manualmente desde **GitHub → Actions → Run workflow**, o exportar bundles `.tar.gz` offline con `./recompilerr-server/export-docker.sh` y `./recompilerr-web/export-docker.sh`.

---

## Contribuir y Licencia

¡Las contribuciones son bienvenidas! Consulta [`CONTRIBUTING.md`](CONTRIBUTING.md) para añadir nuevos adaptadores de consola (`ConsoleAdapter`), proveedores de nube (`CloudStorageProvider` como Dropbox/OneDrive) o mejoras de UI.

Distribuido bajo licencia **MIT** — consulta [`LICENSE`](LICENSE).

---

## Documentación por paquete

- Backend: [`recompilerr-server/README.md`](recompilerr-server/README.md) · [`recompilerr-server/AGENTS.md`](recompilerr-server/AGENTS.md) · [`recompilerr-server/CHANGELOG.md`](recompilerr-server/CHANGELOG.md)
- Frontend: [`recompilerr-web/README.md`](recompilerr-web/README.md) · [`recompilerr-web/AGENTS.md`](recompilerr-web/AGENTS.md) · [`recompilerr-web/CHANGELOG.md`](recompilerr-web/CHANGELOG.md)
