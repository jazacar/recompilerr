[0.0.9]
> Seguridad: los procesos de compilación, que ejecutan código de terceros, ya no reciben el token de GitHub ni heredan `GITHUB_TOKEN` o `RECOMPILERR_JWT_SECRET` del servidor
> Eliminado Tinfoil como fuente de carátulas; se mantienen Nintendo Europe y Wikipedia

[0.0.8]
> Soporte completo para compilar y empaquetar objetivos nativos de **Linux x86_64 general** (`-O3 -march=x86-64`, librerías `.so` autocontenidas + `patchelf` RPATH `$ORIGIN/lib` + lanzador `.sh`) y **Steam Deck optimizado** (AMD Zen 2 `-O3 -march=znver2 -mtune=znver2` / `target-cpu=znver2`, Vulkan RADV, Gamescope 1280×800 y lanzador `-SteamDeck.sh` listo para añadir a Steam)
> Preservación automática de permisos ejecutables Unix (`+x`) al empaquetar archivos `.zip` y verificación estricta de binarios reales ELF 64-bit x86_64
> Retención de historial de artefactos independiente por SO objetivo y soporte de éxito parcial en compilaciones multi-SO
> Librerías nativas Linux de compilación gráfica/audio (`libsdl2-dev`, `libvulkan-dev`, `libgl1-mesa-dev`, `libwayland-dev`, `libasound2-dev`, `patchelf`) preinstaladas en el `Dockerfile`

[0.0.7]
> Arquitectura modular de almacenamiento en la nube (`CloudStorageProvider` + `CloudStorageRegistry`) con soporte completo para Google Drive (OAuth2, listado de carpetas, subida resumible por chunks de 8 MiB y descarga en streaming) y base lista para Dropbox y OneDrive
> Modo de transferencia directa con Drive: importación de ROMs desde Google Drive (`POST /api/v1/cloud/import-rom`) copiando en local y exportación directa de builds compiladas a Drive (`POST /api/v1/games/:id/export-cloud`)
> Modo alternativo de almacenamiento principal en la nube (`storage_backend = "cloud"`): ROMs y builds residen exclusivamente en Google Drive sin persistir archivos en el disco local salvo caché temporal durante las compilaciones
> Cifrado obligatorio AES-256 en streaming para todos los `.zip` subidos o descargados en la nube usando la contraseña global configurada en Ajustes (con soporte de lectura para `.zip` cifrados AES-256 y ZipCrypto)

[0.0.6]
> Estandarización de partidas guardadas portables en la carpeta `recompilerr-saves/` en la raíz del juego (OpenCode parchea la ruta de guardado al compilar o envuelve con launcher Windows)
> Exclusión automática de `recompilerr-saves/` en el empaquetador `.zip` para poder descomprimir actualizaciones encima sin sobrescribir partidas

[0.0.5]
> Descarga automática de carátulas desde internet (Nintendo Europe oficial, Tinfoil por TitleID base y Wikipedia) al subir juegos, al renombrar y en backfill al arrancar el servidor
> Nuevo endpoint `POST /api/v1/games/:id/cover/fetch` para buscar o refrescar carátulas bajo demanda
> Reordenación de capas del Dockerfile para cachear toolchains y acelerar futuras compilaciones Docker

[0.0.4]
> Nuevo endpoint `GET /api/v1/settings/opencode-usage` con cuotas restantes de OpenCode Go (ventana móvil 5h, semanal y mensual) y estadísticas locales de OpenCode CLI
> Limpieza automática de códigos de color ANSI en los logs de compilación

[0.0.3]
> Eliminación del timeout fijo de 30 minutos en compilaciones (sin límite por defecto, configurable opcionalmente con `RECOMPILERR_BUILD_TIMEOUT_SECS`)
> Caché incremental de repositorios en reintentos (`git fetch/reset` conservando objetos y carpetas de build en lugar de borrar el workspace)
> Mayor margen de espera en triage, diagnóstico y prueba de conexión con modelos de razonamiento

[0.0.2]
> Integración real de OpenCode CLI v2 y toolchains de compilación (Rust con `x86_64-pc-windows-gnu`, `mingw-w64`, `clang`, `cmake`, `ninja`) dentro de la imagen Docker
> Descubrimiento multi-fuente con `awesome-switch-recomp`, filtro estricto anti-falsos positivos, streaming concurrente de stdout/stderr y empaquetado `.zip` en streaming sin stubs falsos
> Nuevo selector de modelo de OpenCode persistido en ajustes y endpoint `GET /api/v1/settings/opencode-models`

[0.0.1]
> Primera versión funcional del servidor Rust (Axum + SQLite WAL + OpenAPI + SSE)
> Autenticación JWT con roles ADMIN/USER, subida de ROMs por chunks, soporte inicial de Nintendo Switch (`prod.keys`), planificación de CPU/franjas silenciosas y exportación Docker
