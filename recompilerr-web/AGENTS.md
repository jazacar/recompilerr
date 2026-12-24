# AGENTS.md — `recompilerr-web`

Guía de arquitectura, diseño, capas y reglas de desarrollo para agentes y desarrolladores que trabajen en la interfaz web de **Recompilerr** (**React + TypeScript + Vite**).

---

## 1. Contexto y Principios del Proyecto

- **Qué es:** Interfaz web SPA moderna (estética gaming limpia, tema Oscuro / Claro / Automático, bilingüe ES/EN) para gestionar bibliotecas de ROMs, seguir compilaciones en tiempo real por SSE, descargar builds portables en un clic y configurar OpenCode, CPU, horarios silenciosos, consolas y usuarios.
- **Desacople total del backend:** `recompilerr-web` y `recompilerr-server` son **dos paquetes independientes del mismo monorepo**, sin código ni tipos compartidos. El frontend es **100% stateless** (en producción se sirve con Nginx haciendo proxy de `/api/*` hacia `recompilerr-server:8080`; en desarrollo usa el proxy de `vite.config.ts`). Solo guarda en `localStorage` el token JWT, el tema visual y el idioma.
- **Contrato único:** la API REST `/api/v1/*` y el canal SSE `/api/v1/events` de `recompilerr-server`. Nunca hardcodear datos demo en producción ni duplicar lógica de negocio del servidor en el cliente.

---

## 2. Filosofía Arquitectónica (Playbook Pragmático)

Este proyecto traslada la filosofía del Playbook Android directamente a React + TypeScript:

1. **Simplicidad pragmática, cero sobreingeniería:**
   - **Prohibido** crear capas `domain/`, `usecases/`, `mappers/`, ni añadir gestores de estado pesados (Redux, MobX, etc.).
   - **Modelos "Todo en Uno" (`src/data/model/`):** las interfaces TypeScript coinciden 1:1 en `snake_case` con el JSON del backend y viajan directamente desde `ApiClient` → `Repository` → `use*ViewModel` → `*State` → `Screen`.
2. **Flujo unidireccional estricto:**
   ```text
   *Screen.tsx (pinta *State e invoca callbacks del ViewModel)
        ▲  estado inmutable *State       │  acciones
        │                                ▼
   use*ViewModel.ts  ──(inyecta via DI)──▶  *Repository (Interfaz + Impl)  ──▶  ApiClient / SSE
   ```
   - Una `*Screen.tsx` **nunca** llama directamente a `fetch`, `ApiClient` ni `localStorage`: solo consume su `use*ViewModel` (o contextos globales de sesión/tema/i18n/toast).
   - Un `use*ViewModel.ts` solo depende de las interfaces de repositorio inyectadas mediante `useAppContainer()`.
3. **Regla de oro — Máximo 1 elemento top-level por fichero:**
   - **1 componente React por `.tsx`**: prohibido dejar subcomponentes auxiliares privados dentro de una `*Screen.tsx` o dentro de otro componente. Cada subcomponente vive en su propio fichero en `components/` (de pantalla) o `src/ui/components/` (transversal).
   - **1 interface / type / enum por `.ts`**: en `src/data/model/` y `src/ui/components/`, cada tipo o modelo tiene su propio fichero con el mismo nombre (ej. `AppButton.tsx` + `AppButtonVariant.ts` + `AppButtonSize.ts`).
   - Cada repositorio se divide en interfaz e implementación: `<Entidad>Repository.ts` y `<Entidad>RepositoryImpl.ts`.
4. **Contenedor DI único (`src/di/`):**
   - `appContainer.ts` instancia una sola vez `TokenStore`, `ApiClient`, `EventStreamClient` y todos los `*RepositoryImpl`, exponiéndolos mediante `AppContainerContext` y `useAppContainer()`. En tests se sustituye por un contenedor con `Fake*Repository`.

---

## 3. Estructura de Capas y Carpetas

```text
recompilerr-web/
├── package.json                      # Dependencias y scripts (version sincronizada desde VERSION)
├── VERSION                           # Versión semántica x.x.x
├── CHANGELOG.md                      # Historial de versiones en formato [x.x.x] + líneas "> ..."
├── Dockerfile / nginx.conf           # Multi-stage: node:22-alpine -> nginx:1.27-alpine (SPA + proxy /api/ + SSE)
├── export-docker.sh / .command       # Sincroniza VERSION -> package.json, construye linux/amd64 y exporta .tar.gz
├── public/assets/                    # Branding (logos) e iconos SVG estáticos
├── src/
│   ├── main.tsx / App.tsx            # Arranque: ThemeProvider, I18nProvider, AppContainerProvider, ToastProvider, SessionProvider
│   ├── di/                           # Contenedor único DI (appContainer, AppContainerContext, AppContainerType, useAppContainer)
│   ├── data/
│   │   ├── model/                    # 1 interface/type por archivo (snake_case 1:1 con backend)
│   │   ├── remote/                   # ApiClient (HTTP + uploads/downloads), EventStreamClient (SSE), TokenStore, ApiError
│   │   └── repo/                     # Auth, Game, Settings y User Repository (Interfaz + Impl)
│   ├── i18n/                         # es.json, en.json, I18nContext, useI18n (claves prefijadas por ruta)
│   ├── styles/
│   │   ├── tokens.css                # Tokens CSS semánticos (colores, superficies, estados, radios, tipografía, dark/light)
│   │   ├── od-layout.css             # Primitivas de layout (od-stack, od-row, od-cluster, od-field, od-fill)
│   │   ├── components.css            # Estilos de componentes (botones, tarjetas, badges, barras, cuotas, modales)
│   │   └── app.css                   # Layout de pantallas (auth, shell, biblioteca, detalle, ajustes)
│   ├── ui/
│   │   ├── theme/                    # Sistema de tema en 5 archivos (Palette, Colors, Dimens, ThemeTokens, Theme + hook)
│   │   ├── app/                      # Estado global de sesión (SessionProvider, SessionState, useSession)
│   │   ├── components/               # Componentes UI reutilizables (AppButton, AppDialog, AppIcon, CoverVisual, StatusBadge, OsBadge, ProgressBar, ConfirmDialog, Toast...)
│   │   ├── auth/
│   │   │   ├── route/AuthRoute.ts    # Rutas /setup y /login
│   │   │   ├── setup/                # SetupScreen + SetupState + useSetupViewModel + components/
│   │   │   └── login/                # LoginScreen + LoginState + useLoginViewModel
│   │   └── main/
│   │       ├── route/                # MainRoute.ts + AppRouter.tsx (guardias de setup/auth/RBAC)
│   │       ├── shell/                # AppShell + Sidebar + MobileTopbar + MobileBottomNav + ServerStatusPill + UploadRomModal + UploadFloatingWidget
│   │       ├── library/              # LibraryScreen + LibraryState + useLibraryViewModel + components/
│   │       ├── gameDetail/           # GameDetailScreen + GameDetailState + useGameDetailViewModel + components/
│   │       └── settings/             # SettingsScreen + SettingsState + useSettingsViewModel + components/ (Account, Ai, OpenCodeUsageCard, Performance, BlackoutScheduleEditor, Consoles, Users, NewUserModal)
│   └── util/
│       ├── AppLogger.ts              # Logger estructurado con niveles y TAG por módulo
│       ├── ConsoleVisualMap.ts       # Metadatos visuales por consola (extensible a N64, Xbox 360...)
│       ├── GameStatusMetaMap.ts      # Tonos, iconos y etiquetas por estado de juego
│       ├── FormatHelper.ts           # Formato de bytes, velocidad, ETA, fechas, números compactos, moneda y cuentas atrás (Temporal / Intl.DurationFormat)
│       ├── FormValidationHelper.ts   # Validación nativa HTML5 con feedback accesible
│       └── RecompilerrTestTags.ts    # Constantes centralizadas `data-testid` agrupadas por ruta
└── tests/
    ├── setup.ts                      # Configuración Vitest + Testing Library + jsdom
    ├── fakes/                        # FakeAuth/Game/Settings/UserRepository + renderWithProviders
    └── ui/                           # Tests de flujos UI por pantalla (Auth, Library, GameDetail, Settings, ThemeAndI18n)
```

---

## 4. Diseño Visual, Accesibilidad y Convenciones

### 4.1 Sistema de Diseño y Temas
- **Estética:** moderna y limpia de inspiración gaming (no estética `*arr` clásica), priorizando lectura rápida de estado y acción directa de descarga.
- **Temas (`auto` / `dark` / `light`):** usar siempre variables CSS semánticas de `src/styles/tokens.css` (`--bg-canvas`, `--bg-surface`, `--bg-elevated`, `--text-primary`, `--text-secondary`, `--brand-primary`, `--status-ready`, `--status-update`, `--status-error`, etc.). Prohibido hardcodear colores que rompan el contraste en tema claro u oscuro.
- **Carátulas (`CoverVisual.tsx`):** proporción vertical `500 / 809` con `object-fit: contain` sobre fondo oscuro limpio para soportar tanto packshots verticales (`500×809`) como carátulas cuadradas (`512×512`) sin recortes, y placeholder elegante con monograma + TitleID cuando no hay imagen.
- **Responsive:** probar siempre escritorio (`1440px`), tablet y móvil (`360px`); evitar desbordamiento horizontal y usar las clases `od-stack` / `od-row` / `od-cluster` con `flexWrap` cuando corresponda.

### 4.2 RBAC en Interfaz (`ADMIN` vs `USER`)
- **`ADMIN`:** acceso completo a subir ROMs (`+`), buscar proyectos, recompilar, editar/borrar juegos, buscar carátula online, ver estrategia de OpenCode y consola técnica de logs, y las 5 pestañas de Ajustes (`account`, `ai`, `perf`, `consoles`, `users`).
- **`USER`:** acceso a biblioteca, detalle simplificado del juego (sin estrategia ni logs técnicos), descarga de builds portables y únicamente la pestaña `account` en Ajustes (tema, idioma, cambio de contraseña y cierre de sesión).

### 4.3 Internacionalización (`src/i18n/`)
- **Prohibido texto visible hardcodeado** en componentes `.tsx`: todo texto debe ir en `src/i18n/es.json` y `src/i18n/en.json` simultáneamente.
- **Prefijo por ruta obligatorio:** `common_*`, `auth_setup_*`, `auth_login_*`, `main_shell_*`, `main_library_*`, `main_game_detail_*`, `main_settings_*`.

### 4.4 Estándares Web Modernos
- Preferir elementos nativos accesibles: `<dialog>` (`AppDialog`), `<progress>` con estilos separados `::-webkit-progress-value` / `::-moz-progress-bar` (nunca agrupar ambos pseudo-elementos en una misma regla CSS), `<select>` con `<optgroup>`, y atributos ARIA (`aria-label`, `aria-describedby`, `role="status"`).
- Formatear fechas, números, monedas y cuentas atrás con APIs estándar (`Intl.DateTimeFormat`, `Intl.NumberFormat`, `Temporal` + `Intl.DurationFormat` con fallback seguro para navegadores sin `Temporal`).
- Atributos HTML5 `pattern`: en JSX escapar el guion dentro de clases de caracteres (`[a-zA-Z0-9._\\-]{3,24}`) para evitar errores de regex Unicode `/v` en navegadores modernos.

### 4.5 Tiempo Real (SSE) y Subidas Grandes
- `SessionProvider` mantiene la suscripción a `/api/v1/events` (SSE) y redistribuye `game_updated`, `game_deleted` y `server_status` a las pantallas activas.
- Las subidas de ROMs multi-GB se envían por chunks (`PATCH /api/v1/uploads/:id` con `X-Chunk-Offset`) gestionadas desde el shell para no interrumpir la navegación (`UploadFloatingWidget`).
- En `nginx.conf`, mantener `proxy_buffering off` para `/api/v1/events` y `client_max_body_size` suficiente para chunks de hasta 64 MB.

---

## 5. Testing, Versionado y Despliegue

### 5.1 Testing con Fakes (Sin Mocks de Red)
- Todos los tests de UI en `tests/ui/` usan `renderWithProviders` inyectando `Fake*Repository` desde `tests/fakes/`.
- Cualquier elemento interactivo o bloque relevante nuevo debe registrar su identificador en `src/util/RecompilerrTestTags.ts` y cubrirse en el test de su pantalla.

### 5.2 Validación Obligatoria Antes de Entregar Cambios
```bash
npm run typecheck && npm test && npm run build
```
- **0 errores** de TypeScript (`tsc --noEmit`), **100% de tests Vitest en verde** y build de producción limpio (`vite build`).

### 5.3 Versionado, `CHANGELOG.md` y Exportación Docker
- Al preparar una nueva release:
  1. Incrementar `VERSION` en formato `x.x.x`.
  2. Añadir la entrada arriba de todo en `CHANGELOG.md` respetando el formato:
     ```markdown
     [0.0.5]
     > Descripción clara del cambio o arreglo
     ```
  3. Exportar la imagen con `./export-docker.sh` (sincroniza `package.json`, construye `recompilerr-web:<ver>` para `linux/amd64` y guarda el `.tar.gz` en `dist-docker/`, excluido de Git).
