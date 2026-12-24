# Recompilerr

**Self-hosted static game recompilation manager** powered by Rust, React, and OpenCode AI.

Sube tus dumps `.zip` (Nintendo Switch en V1, arquitectura modular preparada para N64, Xbox 360 y más), deja que OpenCode localice el proyecto de recompilación estática en GitHub y lo compile automáticamente en segundo plano respetando tus límites de CPU y franjas silenciosas, y descarga un `.zip` portable plug-and-play para **Windows**, **Linux x86_64** o **Steam Deck (Zen 2)**.

---

## Estructura del monorepo

```text
recompilerr/
├── recompilerr-server/   # Backend en Rust (Axum + SQLite WAL + OpenAPI 3.1 + SSE + OpenCode CLI)
├── recompilerr-web/      # Frontend web desacoplado (React 19 + TypeScript + Vite + Nginx)
├── docker-compose.yml    # Despliegue listo para producción desde GHCR
└── .github/workflows/    # CI y publicación automática en ghcr.io por componente
```

> El frontend y el backend permanecen completamente desacoplados mediante REST `/api/v1/*` + SSE, listos para añadir futuros clientes nativos (como `recompilerr-android/`) en este mismo monorepo.

---

## Funcionalidades principales

- **Descubrimiento y compilación asistida por OpenCode AI**: búsqueda multi-fuente de proyectos de recompilación, selector de modelo en vivo (OpenCode Zen / OpenCode Go / personalizado), medidor de cuotas (5h, semanal, mensual) y diagnóstico automático de errores.
- **Compilación multiplataforma real**:
  - **Windows x64**: cross-compilación portable `.exe` listo para doble clic.
  - **Linux x86_64 (Portable)**: compilación nativa `-O3 -march=x86-64`, librerías `.so` autocontenidas (`patchelf` `$ORIGIN/lib`) y lanzador `.sh` con permisos `+x`.
  - **Steam Deck (SteamOS · Zen 2)**: compilación optimizada `-O3 -march=znver2 -mtune=znver2` / `target-cpu=znver2`, Vulkan RADV + Gamescope 1280×800 y lanzador `-SteamDeck.sh` listo para **Añadir a Steam**.
- **Estándar portable de partidas (`recompilerr-saves/`)**: las partidas se guardan junto al juego y nunca se sobrescriben al descomprimir actualizaciones encima.
- **Google Drive modular con cifrado obligatorio AES-256** (extensible a Dropbox y OneDrive):
  - **Transferencia directa**: importa ROMs desde Google Drive y guarda builds portables directamente a Drive en `.zip` cifrado con tu contraseña global.
  - **Almacenamiento principal en la nube**: usa Google Drive como disco principal sin persistir ROMs ni builds en el servidor local (solo caché temporal durante las compilaciones).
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
cargo test
RECOMPILERR_SIMULATE_PIPELINE=true cargo run

# 2. Frontend (puerto 5173 con proxy a /api)
cd recompilerr-web
npm install
npm test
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

## Documentación por paquete

- Backend: [`recompilerr-server/README.md`](recompilerr-server/README.md) · [`recompilerr-server/AGENTS.md`](recompilerr-server/AGENTS.md) · [`recompilerr-server/CHANGELOG.md`](recompilerr-server/CHANGELOG.md)
- Frontend: [`recompilerr-web/README.md`](recompilerr-web/README.md) · [`recompilerr-web/AGENTS.md`](recompilerr-web/AGENTS.md) · [`recompilerr-web/CHANGELOG.md`](recompilerr-web/CHANGELOG.md)
