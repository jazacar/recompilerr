# AGENTS.md — `recompilerr-server`

Guía de arquitectura, diseño, capas y reglas de desarrollo para agentes y desarrolladores que trabajen en el backend de **Recompilerr** (servidor self-hosted de recompilación estática de videojuegos en **Rust**).

---

## 1. Contexto y Principios del Proyecto

- **Qué es:** Servidor API REST + SSE + motor de compilación en segundo plano que ingesta dumps `.zip` de consolas (Nintendo Switch V1 inicialmente, escalable a N64, Xbox 360, etc.), busca repositorios de recompilación estática con **OpenCode CLI v2**, compila ejecutables portables listos para doble clic (Windows x64 inicialmente, preparado para Linux/macOS) y gestiona multiusuario, cuotas de CPU, horarios silenciosos y carátulas automáticas.
- **Desacople estricto:** `recompilerr-server` y `recompilerr-web` son **dos paquetes independientes del mismo monorepo**, sin código ni tipos compartidos. El único contrato entre backend y clientes (web actual o futura app nativa Android) es la API versionada `/api/v1/*`, el stream SSE `/api/v1/events` y el esquema OpenAPI 3.1 en `/api/v1/openapi.json`.
- **Contenedor autocontenido y stateless en código:** toda la información persistente (SQLite, `jwt.secret`, carátulas, `prod.keys`, ROMs, builds portables, cachés de repos y datos de OpenCode) vive exclusivamente bajo `RECOMPILERR_DATA_DIR` (`/data` en Docker) o sus volúmenes configurables (`ROMS_DIR`, `BUILDS_DIR`, `WORK_DIR`). Actualizar la imagen Docker nunca debe perder datos.

---

## 2. Filosofía Arquitectónica (Playbook Pragmático)

Este proyecto adapta la filosofía de simplicidad pragmática del Playbook:

1. **Prohibida la sobreingeniería:**
   - **NO crear** carpetas `domain/`, `usecases/`, `interactors/` ni `mappers/`.
   - **NO duplicar** modelos en `Entity` + `Dto` + `DomainModel` + `ResponseModel`.
2. **Modelos "Todo en Uno" (`src/data/model/`):**
   - Un único `struct` o `enum` en `snake_case` deriva `Serialize`, `Deserialize` y `utoipa::ToSchema`, y viaja sin transformaciones desde el repositorio hasta el handler HTTP y el evento SSE.
   - **Regla de 1 elemento por fichero:** cada `struct`/`enum` de modelo vive en su propio archivo `.rs` (ej. `game.rs`, `game_status.rs`, `opencode_quota_window.rs`).
3. **Repositorios por Trait + Impl (`src/data/repo/`):**
   - Cada entidad persistida define su interfaz en `<entidad>_repository.rs` y su implementación SQLx en `<entidad>_repository_impl.rs`.
   - Permite testear toda la lógica con **Fakes en memoria** (`tests/fakes/`) sin frameworks de mocking.
4. **Contenedor DI único (`src/di/app_state.rs`):**
   - `AppState` concentra todas las dependencias (`Arc<ServerConfig>`, repositorios, `ConsoleRegistry`, `AiProvider`, `DiscoveryService`, `CoverFetcher`, `BuildRunner`, `RecompScheduler`, `upload_sessions`, `sse_tx`).
   - Expone `AppState::from_config(...)` para producción/integración y `AppState::from_parts(...)` para inyectar Fakes en tests unitarios.

---

## 3. Estructura de Capas y Módulos

```text
recompilerr-server/
├── Cargo.toml / Cargo.lock           # Manifiesto Rust (sincronizado desde VERSION al exportar)
├── VERSION                           # Versión semántica x.x.x (fuente de verdad para Docker)
├── CHANGELOG.md                      # Historial de versiones en formato [x.x.x] + líneas "> ..."
├── Dockerfile                        # Multi-stage: rust:bookworm -> debian:bookworm-slim + toolchains + OpenCode CLI v2
├── export-docker.sh / .command       # Sincroniza VERSION -> Cargo.toml, compila linux/amd64 y exporta .tar.gz
├── migrations/
│   └── 001_initial.sql               # Esquema inicial SQLite (WAL + foreign keys, auto-migrado al arrancar)
├── src/
│   ├── main.rs                       # Entrypoint: logging, ServerConfig, AppState, Axum server
│   ├── lib.rs                        # Re-exports para tests de integración y unitarios
│   ├── config.rs                     # ServerConfig desde variables de entorno + creación de subdirectorios
│   ├── seed.rs                       # Seed opcional (RECOMPILERR_DEMO_SEED=true, desactivado por defecto)
│   ├── di/
│   │   └── app_state.rs              # Contenedor único de dependencias
│   ├── data/
│   │   ├── local/database.rs         # Pool SQLite con WAL, busy_timeout y sqlx::migrate!
│   │   ├── model/                    # 1 struct/enum por archivo (snake_case, serde + utoipa)
│   │   └── repo/                     # Traits (*_repository.rs) + implementaciones SQLx (*_repository_impl.rs)
│   ├── api/
│   │   ├── router.rs                 # Enrutado /api/v1/*, CORS, límites de body y OpenAPI 3.1 (ApiDoc)
│   │   ├── auth_middleware.rs        # Extractores AuthUser y AdminUser (JWT Bearer o ?token= en descargas/SSE)
│   │   ├── error.rs                  # ApiError -> JSON uniforme { code, error }
│   │   └── handlers/                 # Handlers delgados por recurso (auth, users, consoles, games, upload, downloads, settings, events)
│   ├── engine/
│   │   ├── ai/
│   │   │   ├── ai_provider.rs        # Trait AiProvider (list_models, get_usage, test_connection, discover_project, diagnose_error)
│   │   │   ├── opencode_provider.rs  # Integración real con OpenCode CLI v2, GitHub, awesome-switch-recomp y cuotas OpenCode Go
│   │   │   └── discovery_service.rs  # Orquestación de descubrimiento, actualización de BD y eventos SSE
│   │   ├── builder/
│   │   │   ├── build_runner.rs       # Trait BuildRunner + LocalSubprocessRunner + DockerRunner
│   │   │   └── portable_packager.rs  # Empaquetado .zip en streaming + protección de recompilerr-saves/
│   │   ├── console/
│   │   │   ├── console_adapter.rs    # Trait ConsoleAdapter (inspección de ROMs y validación de claves)
│   │   │   ├── console_registry.rs   # Registro extensible de consolas
│   │   │   └── switch_adapter.rs     # Implementación Nintendo Switch (TitleID, .zip, prod.keys)
│   │   ├── cover/
│   │   │   └── cover_fetcher.rs      # Descarga automática de carátulas sin API keys (Nintendo EU -> Tinfoil -> Wikipedia)
│   │   └── scheduler/
│   │       └── recomp_scheduler.rs   # Cola de compilación, límites de CPU, franjas silenciosas y escaneo periódico
│   └── util/
│       ├── app_logger.rs             # Logging estructurado con tracing
│       ├── crypto.rs                 # Argon2id, JWT HS256, enmascarado de tokens, jwt.secret
│       └── file_storage.rs           # SHA-256 en streaming y estadísticas reales de disco (sysinfo)
└── tests/
    ├── fakes/                        # Implementaciones en memoria de repositorios, AiProvider y BuildRunner
    ├── unit_tests.rs                 # Tests unitarios puros y de scheduler con Fakes
    └── api_tests.rs                  # Tests HTTP end-to-end contra Axum Router + SQLite temporal
```

---

## 4. Flujo de Datos y Reglas de Cada Subsistema

### 4.1 API, Seguridad y RBAC (`src/api/`)
- Todos los endpoints van bajo `/api/v1/*` y deben estar registrados en `ApiDoc` (`src/api/router.rs`) para mantener `/api/v1/openapi.json` actualizado.
- **RBAC estricto:**
  - `AdminUser`: gestión de usuarios, ajustes globales, OpenCode/modelos/cuotas, subida de ROMs, claves de consola, edición/borrado de juegos, búsqueda y recompilación.
  - `AuthUser`: lectura de catálogo, estado del servidor, descarga de builds portables y SSE.
  - **Redacción obligatoria para `USER`:** nunca exponer `strategy`, `logs` técnicos ni tokens a usuarios normales (usar `Game::redact_for_user()`).
- **Compatibilidad de ajustes persistidos:** en `SettingsRepositoryImpl::PersistedSettings`, todo campo nuevo debe llevar `#[serde(default = "...")]` para no romper bases de datos SQLite de versiones anteriores al actualizar el contenedor.

### 4.2 Motor de IA y OpenCode (`src/engine/ai/`)
- Invocar siempre OpenCode CLI v2 con **`--standalone`** (evita colisiones con el puerto del servicio gestionado `49374`) y con directorios `XDG_{DATA,CONFIG,CACHE,STATE}_HOME` aislados en `<WORK_DIR>/.opencode/`.
- Pasar tanto `OPENCODE_API_KEY` como `OPENCODE_GO_API_KEY` para dar soporte transparente a cuentas OpenCode Zen y OpenCode Go.
- **Descubrimiento estricto:** combinar `awesome-switch-recomp` + búsquedas inteligentes en GitHub + evaluación de OpenCode. El filtro determinista (`text_matches_game`) nunca debe hacer falsos positivos por palabras genéricas de franquicia (ej. no confundir *Mario Kart World* con *Mario Kart 8 Deluxe* o *Super Mario Party Jamboree*).
- **Modelos y cuotas:**
  - `GET /api/v1/settings/opencode-models` ejecuta `opencode models --standalone` con fallback curado.
  - `GET /api/v1/settings/opencode-usage` consulta en paralelo la API de OpenCode Go (`https://opencode.ai/inference/go/v1/usage` con fallback `/zen/go/v1/usage`) para ventana 5h/semanal/mensual y `opencode stats --standalone --all --cost --json` para consumo local del servidor.

### 4.3 Motor de Compilación y Empaquetado (`src/engine/builder/`)
- **Runner adaptable:** `create_build_runner("auto")` usa `DockerRunner` si existe `/var/run/docker.sock` y cae automáticamente a `LocalSubprocessRunner` (con `nice` + `taskset` para respetar `cpu_assigned`) cuando no existe.
- **Sin timeout fijo de compilación:** la recompilación estática puede durar horas. `configured_build_timeout()` devuelve `None` por defecto (solo aplica tope si `RECOMPILERR_BUILD_TIMEOUT_SECS > 0`).
- **Caché incremental:** al reintentar el mismo repositorio, no borrar `repo_dir`; ejecutar `git fetch --depth 1` + `git reset --hard FETCH_HEAD` conservando objetos `.o`, `build/`, `target/` y toolchains descargadas.
- **Streaming de logs limpio:** leer `stdout` y `stderr` de forma concurrente en tareas Tokio separadas, limpiar códigos de escape ANSI (`strip_ansi_codes`) y acotar el historial en RAM y SQLite (máx. 500 líneas).
- **Regla estricta de honestidad:** cuando `simulate == false`, **jamás** empaquetar ejecutables dummy/stub. `verify_staged_portable_output` verifica un ejecutable PE real (`MZ`, >= 1024 bytes) para Windows y `package_portable_zip(..., allow_stub_fallback = false)` falla limpiamente si no hay artefactos reales.
- **Estándar portable `recompilerr-saves/`:**
  - El prompt de OpenCode exige redirigir los guardados/ajustes del juego a `<exe_dir>/recompilerr-saves/` (parcheando el código fuente o mediante launcher ligero `.exe` con `mingw-w64`).
  - `portable_packager.rs` **excluye siempre cualquier fichero o carpeta `recompilerr-saves/`** al crear el `.zip` (en streaming `std::io::copy` + `.large_file(true)`), garantizando que descomprimir una actualización encima nunca pise partidas del usuario.

### 4.4 Carátulas Automáticas (`src/engine/cover/`)
- Descarga sin API keys en cascada: **Nintendo Europe oficial** (priorizando packshots verticales `500×809` y luego arte oficial `500×500`) → **Tinfoil Media por TitleID base** (normalizando `...800` → `...000`) → **Wikipedia REST API**.
- Verifica magic bytes reales (JPEG/PNG/WebP) antes de escribir en `<DATA_DIR>/covers/`.
- Se ejecuta automáticamente en segundo plano al subir juegos (`complete_upload`), al renombrar si falta carátula, en backfill al arrancar el servidor (`spawn_backfill_missing_covers`), y bajo demanda en `POST /api/v1/games/:id/cover/fetch`. Nunca sobreescribe carátulas existentes salvo petición explícita (`overwrite_existing = true`).
- En `cover_url` añadir siempre query de cache-busting `?v=<unix_ts>`.

### 4.5 Escalabilidad Multi-Consola (`src/engine/console/`)
- Para añadir una nueva consola (ej. N64 o Xbox 360): crear `<consola>_adapter.rs` implementando `ConsoleAdapter`, registrarla en `ConsoleRegistry::new_default()` y extender las fuentes de `CoverFetcher` si aplica. Ningún handler HTTP necesita cambios específicos por consola.

---

## 5. Dockerfile, Versionado, Changelog y Pruebas

### 5.1 Dockerfile y Caché de Capas
- La imagen final (`debian:bookworm-slim`) incluye compiladores C/C++ (`clang`, `lld`, `cmake`, `ninja`, `mingw-w64`), toolchain **Rust + target `x86_64-pc-windows-gnu`**, utilidades de archivo (`unzip`, `zip`, `p7zip-full`, `jq`, `git`) y **OpenCode CLI v2**.
- **Regla de caché:** mantener `ARG APP_VERSION` y `LABEL` **después** de las capas pesadas (`apt-get`, `rustup`, `opencode install`) para que los cambios de versión no invaliden la caché de toolchains.

### 5.2 Reglas de Versionado y `CHANGELOG.md`
- Al preparar una nueva release:
  1. Incrementar `VERSION` en formato `x.x.x` (ej. `0.0.7`).
  2. Añadir la entrada arriba de todo en `CHANGELOG.md` respetando el formato exacto:
     ```markdown
     [0.0.7]
     > Descripción clara del cambio o arreglo
     ```
  3. Exportar la imagen con `./export-docker.sh` (sincroniza `Cargo.toml` automáticamente y genera `dist-docker/recompilerr-server-<ver>-linux-amd64.tar.gz`, excluido de Git).

### 5.3 Validación Obligatoria Antes de Entregar Cambios
```bash
cargo clippy --all-targets -- -D warnings && cargo test
```
- **0 warnings** en Clippy y **100% de tests en verde** (unitarios con Fakes + integración API).
- Todo helper puro nuevo (parsers, filtros, normalizadores, empaquetado) debe llevar su test unitario en `tests/unit_tests.rs`.
- Todo endpoint nuevo debe cubrirse en `tests/api_tests.rs` y quedar expuesto en `/api/v1/openapi.json`.
