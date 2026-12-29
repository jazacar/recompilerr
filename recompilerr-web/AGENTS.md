# AGENTS.md — `recompilerr-web`

Architecture, design, layering and development rules for agents and developers working on the **Recompilerr** web interface (**React + TypeScript + Vite**).

---

## 1. Project Context and Principles

- **What it is:** a modern SPA web interface (clean gaming aesthetic, Dark / Light / Automatic theme, bilingual EN/ES) to manage ROM libraries, follow builds in real time over SSE, download portable builds in one click, and configure OpenCode, CPU, quiet hours, consoles and users.
- **Full decoupling from the backend:** `recompilerr-web` and `recompilerr-server` are **two independent packages in the same monorepo**, with no shared code or types. The frontend is **100% stateless** (in production it is served by Nginx, which proxies `/api/*` to `recompilerr-server:8080`; in development it uses the `vite.config.ts` proxy). It only stores the JWT, visual theme and language in `localStorage`.
- **Single contract:** the `/api/v1/*` REST API and the `/api/v1/events` SSE channel of `recompilerr-server`. Never hardcode demo data in production or duplicate server business logic in the client.

---

## 2. Architectural Philosophy (Pragmatic Playbook)

This project applies the Android Playbook philosophy directly to React + TypeScript:

1. **Pragmatic simplicity, zero overengineering:**
   - **Do not** create `domain/`, `usecases/` or `mappers/` layers, or add heavy state managers (Redux, MobX, etc.).
   - **"All-in-One" models (`src/data/model/`):** TypeScript interfaces match the backend JSON 1:1 in `snake_case` and travel directly from `ApiClient` → `Repository` → `use*ViewModel` → `*State` → `Screen`.
2. **Strict unidirectional flow:**
   ```text
   *Screen.tsx (renders *State and invokes ViewModel callbacks)
        ▲  immutable *State              │  actions
        │                                ▼
   use*ViewModel.ts  ──(injected via DI)──▶  *Repository (Interface + Impl)  ──▶  ApiClient / SSE
   ```
   - A `*Screen.tsx` **never** calls `fetch`, `ApiClient` or `localStorage` directly: it only consumes its `use*ViewModel` (or the global session/theme/i18n/toast contexts).
   - A `use*ViewModel.ts` only depends on the repository interfaces injected through `useAppContainer()`.
3. **Golden rule — at most 1 top-level element per file:**
   - **1 React component per `.tsx`**: do not leave private helper subcomponents inside a `*Screen.tsx` or another component. Each subcomponent lives in its own file in `components/` (screen-specific) or `src/ui/components/` (shared).
   - **1 interface / type / enum per `.ts`**: in `src/data/model/` and `src/ui/components/`, each type or model has its own file with the same name (e.g. `AppButton.tsx` + `AppButtonVariant.ts` + `AppButtonSize.ts`).
   - Each repository is split into interface and implementation: `<Entity>Repository.ts` and `<Entity>RepositoryImpl.ts`.
4. **Single DI container (`src/di/`):**
   - `appContainer.ts` instantiates `TokenStore`, `ApiClient`, `EventStreamClient` and every `*RepositoryImpl` once, exposing the repositories and the `RequestActivity` of the client through `AppContainerContext` and `useAppContainer()`. Tests replace it with a container of `Fake*Repository` instances.

---

## 3. Layer and Folder Structure

```text
recompilerr-web/
├── package.json                      # Dependencies and scripts (placeholder version, never edited)
├── CHANGELOG.md                      # History up to the switch to GitHub Releases (frozen)
├── Dockerfile / nginx.conf           # Multi-stage: node:26-alpine -> nginx:1.31-alpine (SPA + /api/ proxy + SSE)
├── export-docker.sh / .command       # Builds linux/amd64 and exports .tar.gz (version from the git tag)
├── public/assets/                    # Branding (logos) and static SVG icons
├── src/
│   ├── main.tsx / App.tsx            # Startup: ThemeProvider, I18nProvider, AppContainerProvider, ToastProvider, SessionProvider
│   ├── di/                           # Single DI container (appContainer, AppContainerContext, AppContainerType, useAppContainer)
│   ├── data/
│   │   ├── model/                    # 1 interface/type per file (snake_case, 1:1 with the backend)
│   │   ├── remote/                   # ApiClient (HTTP + uploads/downloads), RequestActivity (requests in flight), EventStreamClient (SSE), TokenStore, and the errors: ApiError, HttpError (answer of a proxy), NetworkError (no answer)
│   │   └── repo/                     # Auth, Game, Settings and User Repository (Interface + Impl)
│   ├── i18n/                         # en.json, es.json, I18nContext, useI18n (keys prefixed by route), describeError + useErrorMessage
│   ├── styles/
│   │   ├── tokens.css                # Semantic CSS tokens (colors, surfaces, states, radii, typography, dark/light)
│   │   ├── od-layout.css             # Layout primitives (od-stack, od-row, od-cluster, od-field, od-fill)
│   │   ├── components.css            # Component styles (buttons, cards, badges, bars, quotas, modals)
│   │   └── app.css                   # Screen layouts (auth, shell, library, detail, settings)
│   ├── ui/
│   │   ├── theme/                    # Theme system in 5 files (Palette, Colors, Dimens, ThemeTokens, Theme + hook)
│   │   ├── app/                      # Global session state (SessionProvider, SessionState, useSession, useStorageMode), uploads, cloud imports and exports (UploadProvider, CloudImportsProvider, CloudExportsProvider + TrackedExports) and request hooks (usePendingActions, useRequestOrder, useRequestActivity, usePolling)
│   │   ├── components/               # Reusable UI components (AppButton, AppDialog, AppIcon, CoverVisual, StatusBadge, OsBadge, ProgressBar, LoadingRegion, SkeletonBlock, ConfirmDialog, Toast...)
│   │   ├── auth/
│   │   │   ├── route/AuthRoute.ts    # /setup and /login routes
│   │   │   ├── setup/                # SetupScreen + SetupState + useSetupViewModel + components/
│   │   │   └── login/                # LoginScreen + LoginState + useLoginViewModel
│   │   └── main/
│   │       ├── route/                # MainRoute.ts + AppRouter.tsx (setup/auth/RBAC guards)
│   │       ├── shell/                # AppShell + TopLoadingBar + Sidebar + MobileTopbar + MobileBottomNav + ServerStatusPill + UploadRomModal + UploadConsoleField + useConsoleCheck + UploadFloatingWidget
│   │       ├── library/              # LibraryScreen + LibraryState + useLibraryViewModel + components/
│   │       ├── gameDetail/           # GameDetailScreen + GameDetailState + useGameDetailViewModel + components/
│   │       └── settings/             # SettingsScreen + SettingsState + useSettingsViewModel + components/ (Account, Ai, OpenCodeUsageCard, Storage and its mode, activation, local, cloud and build cache cards, Performance, BlackoutScheduleEditor, Consoles, Users, NewUserModal)
│   └── util/
│       ├── AppLogger.ts              # Structured logger with levels and a TAG per module
│       ├── ClientNavigatorInfo.ts    # Subset of Navigator fields inspected for client OS detection
│       ├── ClientOsHelper.ts         # Client OS detection and preferred ready-build platform resolution
│       ├── openDownload.ts           # Lets the browser download a file by its address
│       ├── ConsoleVisualMap.ts       # Visual metadata per console (extensible to N64, Xbox 360...)
│       ├── DetectedClientOs.ts       # Detected client OS union type
│       ├── GameStatusMetaMap.ts      # Tones, icons and labels per game status
│       ├── GooglePickerHelper.ts     # On-demand Google Picker script loader and file selection helper (with test seam)
│       ├── FormatHelper.ts           # Formatting of bytes, speed, ETA, dates, compact numbers, currency and countdowns (Temporal / Intl.DurationFormat)
│       ├── ZipDirectoryReader.ts     # Names in a local .zip of any size, read from its end
│       ├── FormValidationHelper.ts   # Native HTML5 validation with accessible feedback
│       └── RecompilerrTestTags.ts    # Centralized `data-testid` constants grouped by route
└── tests/
    ├── setup.ts                      # Vitest + Testing Library + jsdom setup
    ├── fakes/                        # FakeAuth/Game/Settings/UserRepository, Slow* variants answered by the test (Deferred) + renderWithProviders
    ├── data/                         # ApiClient tests (requests in flight, errors)
    ├── i18n/                         # Translations of the API errors
    ├── nginx/                        # Logs and /api/ proxy of nginx.conf, with the real nginx image (node --test)
    └── ui/                           # UI flow tests per screen (Auth, Library, GameDetail, Settings, loading states, ThemeAndI18n)
```

---

## 4. Visual Design, Accessibility and Conventions

### 4.1 Design System and Themes
- **Aesthetic:** modern, clean and gaming-inspired (not the classic `*arr` look), prioritizing quick status reading and direct download actions.
- **Themes (`auto` / `dark` / `light`):** always use the semantic CSS variables from `src/styles/tokens.css` (`--bg-canvas`, `--bg-surface`, `--bg-elevated`, `--text-primary`, `--text-secondary`, `--brand-primary`, `--status-ready`, `--status-update`, `--status-error`, etc.). Never hardcode colors that break contrast in the light or dark theme.
- **Cover art (`CoverVisual.tsx`):** vertical `500 / 809` ratio with `object-fit: contain` on a clean dark background, to support both vertical packshots (`500×809`) and square art (`512×512`) without cropping, and an elegant monogram + TitleID placeholder when there is no image.
- **Responsive:** always test desktop (`1440px`), tablet and mobile (`360px`); avoid horizontal overflow and use the `od-stack` / `od-row` / `od-cluster` classes with `flexWrap` where appropriate.

### 4.2 RBAC in the Interface (`ADMIN` vs `USER`)
- **`ADMIN`:** full access to upload ROMs (`+`), search for projects, recompile, edit/delete games, search for cover art online, view the OpenCode strategy and the technical log console, and all 6 Settings tabs (`account`, `ai`, `storage`, `perf`, `consoles`, `users`).
- **`USER`:** access to the library, a simplified game page (no strategy or technical logs), portable build downloads, and only the `account` tab in Settings (theme, language, password change and sign-out).

### 4.3 Internationalization (`src/i18n/`)
- **No hardcoded visible text** in `.tsx` components: all text must be added to `src/i18n/en.json` and `src/i18n/es.json` at the same time. English is the default and fallback language.
- **Mandatory route prefix:** `common_*`, `auth_setup_*`, `auth_login_*`, `main_shell_*`, `main_library_*`, `main_game_detail_*`, `main_settings_*`.

- **Errors:** never show `err.message`. Get the text from `useErrorMessage()`, which translates the `code` of an API error with the key `common_error_<code>` and its `params`, and explains network failures and answers of a proxy. Codes without a translation keep the English text of the server. To translate a new one, add it to `src/data/model/ApiErrorCode.ts` and to both JSON files; `tests/i18n/describeError.test.ts` checks the keys and placeholders. The category of an error is its HTTP `status`, not its `code`.

### 4.4 Modern Web Standards
- Prefer accessible native elements: `<dialog>` (`AppDialog`), `<progress>` with separate `::-webkit-progress-value` / `::-moz-progress-bar` styles (never group both pseudo-elements in the same CSS rule), `<select>` with `<optgroup>`, and ARIA attributes (`aria-label`, `aria-describedby`, `role="status"`).
- Format dates, numbers, currencies and countdowns with standard APIs (`Intl.DateTimeFormat`, `Intl.NumberFormat`, `Temporal` + `Intl.DurationFormat` with a safe fallback for browsers without `Temporal`).
- HTML5 `pattern` attributes: in JSX, escape the hyphen inside character classes (`[a-zA-Z0-9._\\-]{3,24}`) to avoid Unicode `/v` regex errors in modern browsers.

### 4.5 Real Time (SSE) and Large Uploads
- `SessionProvider` keeps the `/api/v1/events` (SSE) subscription and forwards `game_updated`, `game_deleted`, `server_status` and `build_metrics` to the active screens. `EventStreamClient` ignores the event names that are not in its `EVENT_NAMES`.
- `EventStreamClient` reads the stream with `fetch` and the `Authorization` header, and `SseParser` reads its format. It connects again for as long as the session is valid: after an error, a silence of 45 s (the server writes every 15 s), and at once when the browser is online again, or when the tab is visible again and there is no connection or it has been silent for that long. Then it sends `reconnected`, which does not come from the server: a screen that shows live data must load it again in the background, because events may have been lost.
- `build_metrics` (`BuildMetrics`) is the live CPU use of a running build, sent only to `ADMIN` and never stored: it is not part of `Game`. The game page keeps the last sample of the open game, also while it reloads that game, and drops it when the game changes or stops being `recompiling`.
- The server shows the games of one storage at a time. `useStorageMode` gives the active mode: offer cloud actions only when `isCloud` (a connected provider is not enough), and load data again when its `scope` changes.
- The web has no switch for the cloud providers: offer only what `/api/v1/cloud/providers` marks as `enabled` and not `future`, so a server that does not offer WebDAV looks the same as before. Only WebDAV can store files without encryption: say "AES-256" or ask for the ZIP password only when `encryptsFiles` of `useStorageMode` (or `encrypt_files` of the settings) says so.
- Imports from a WebDAV storage go on in the server without events or percentage: `CloudImportsProvider` asks for `/api/v1/cloud/imports` and `useCloudImports` gives them to any screen. `cloud_import_running` is not an error: the import goes on. One that fails with `console_undetermined` offers to choose the console, which opens the dialog again with its file (`askConsole`).
- Exports of builds always go through `exportBuild` of `useCloudExports`, never straight to the repository. With WebDAV they are sent with `background` and go on in the server; with Google Drive the answer is the file. `CloudExportsProvider` asks for `/api/v1/cloud/exports` only while one that this browser started is running. `TrackedExports` keeps those in `localStorage`, by user and storage, because the server forgets its list when it restarts: one that is no longer there can have ended well, so never say that it failed or that there is no file. `CloudTasksWidget` shows imports and exports together, and while one runs the storage settings say that they cannot change.
- What has no event is asked for with `usePolling`, which stops in a hidden tab and asks at once when it is visible again.
- A game with `pending_uploads` has finished builds that are not in the cloud yet. If it has no other build, its status is `failed`, but it is not an error: check it with `isWaitingForUpload` wherever the status is shown, filtered or sorted, and do not offer to build that platform again.
- `QueuedBanner` explains why a queued game does not start. It knows a wait for disk space and the quiet hours by the `progress_label` of the server. What a build waits for names other games and files, so it comes from the log, which only `ADMIN` gets.
- **Downloads:** ask the repository for a link (`createDownloadUrl`, `createBuildLogUrl`) and pass it at once to `openDownload`: it expires in minutes, unless its download started. The browser downloads the file by itself, never the page with `fetch`. A `405` means that the server is older than the web, and has its own message.
- Multi-GB ROM uploads are sent in chunks (`PATCH /api/v1/uploads/:id` with `X-Chunk-Offset`) and managed from the shell so navigation is not interrupted (`UploadFloatingWidget`).
- The server decides the console of a file (`/consoles/detect`): never write that rule here. `useConsoleCheck` asks it before the upload with the names in the .zip, or before an import from the cloud with the file name only, and then `auto` lets the server look inside. A server without that route works as before. What the user chose is never changed, only warned about.
- In `nginx.conf`, keep `proxy_buffering off` for `/api/v1/events` and a `client_max_body_size` large enough for chunks of up to 64 MB.
- A build download can be paused or resumed: keep `send_timeout` long, `proxy_buffering off`, and no `proxy_cache`, which removes `Range` and `If-Range`.
- The access log of `nginx.conf` has no query strings. The error log cannot be formatted, so the routes that the browser opens with a query string (events, build downloads and build logs) have a nested location without it: add any new one there. `node --test tests/nginx/logs.mjs` checks it with the nginx image (it needs Docker, and Web CI runs it).
- `firmware_keys` of a console is only a warning: show it for `mismatch`, and nothing for any other value or without the field (older servers). Uploads of keys and firmware are never blocked because of it.

### 4.6 Loading and Pending States
- **Global bar:** `ApiClient` counts every request in flight and `TopLoadingBar` shows it after 150 ms. Pass `background: true` for requests that the user did not ask for (reloads caused by an SSE event) or that show their own progress (ROM uploads).
- **Actions:** a ViewModel runs each action that waits for the server through `run(target, action, task)` of `usePendingActions`, which ignores a second click even before React renders. The target is the item (a game, a user, a form), so that a busy one does not block the others. Buttons use `AppButton[loading]` and keep the same text.
- **Switches, lists and sliders** of Settings use `adjustSettings`: the new value is shown at once and goes back if it is not saved.
- **Old answers:** use `useRequestOrder` when a request can be repeated or can end after leaving the screen. Never replace the text that the user is typing with an answer.
- **Skeletons:** build them with `SkeletonBlock` inside a `LoadingRegion` (it announces the loading and hides the blocks from screen readers), with the CSS classes of the real content so that nothing moves when it arrives. Slow data gets its own skeleton inside its card and never blocks the rest of the screen.

---

## 5. Testing, Versioning and Deployment

### 5.1 Testing with Fakes (No Network Mocks)
- Every UI test in `tests/ui/` uses `renderWithProviders`, injecting the `Fake*Repository` classes from `tests/fakes/`.
- Any new interactive element or relevant block must register its identifier in `src/util/RecompilerrTestTags.ts` and be covered in its screen's test.

### 5.2 Mandatory Validation Before Delivering Changes
```bash
npm run typecheck && npm test && npm run build
```
- **0 TypeScript errors** (`tsc --noEmit`), **100% passing Vitest tests** and a clean production build (`vite build`).

### 5.3 Versioning
- The version comes from the `web-vX.Y.Z` git tag and reaches the build through the `APP_VERSION` build argument. Never edit the placeholder in `package.json` or bump versions in a PR.
- Release notes live in GitHub Releases, generated from PR titles. `CHANGELOG.md` is frozen: do not add entries.
- `./export-docker.sh` builds a local image and saves it to `dist-docker/` (excluded from Git).
