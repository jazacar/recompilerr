[0.0.8]
> Security: generated passwords for new users now come from the browser's cryptographic random generator, with no character bias
> Security: log messages no longer reach the console as a format string
> Updated development dependencies (`vitest` 5, `jsdom` 31) to clear every `npm audit` finding

[0.0.7]
> English is now the default language; Spanish is still available in Settings → My Account & Appearance

[0.0.6]
> New independent switches in Settings → Consoles & Target OS to enable **Linux x86_64 (Portable)** and **Steam Deck (SteamOS · Zen 2)** builds alongside Windows
> Interactive platform selector (Windows / Linux / Steam Deck) in the game page download box, for both direct downloads and "Save to Google Drive", showing exact instructions and size for each OS
> Multi-OS badges in the library, and build history labeled by operating system

[0.0.5]
> New **Cloud & Drive** tab in Settings (ADMIN) to connect Google Drive via OAuth2, set the global ZIP encryption password (AES-256), choose folders, and switch between local disk and Google Drive as primary storage
> Source selector in the "Add game" dialog with a Google Drive browser to import ROMs directly from the cloud
> "Save to Google Drive" action on the game page, build history and library to send portable builds straight to Drive as password-encrypted `.zip` files

[0.0.4]
> "Search online" button in the game edit dialog to download or update cover art in one click

[0.0.3]
> OpenCode usage and quota panel in Settings → AI Agent, showing the remaining quota and reset time for the 5h, weekly and monthly windows alongside the server's local usage

[0.0.2]
> OpenCode model selector in Settings → AI Agent grouped by provider (OpenCode Zen / OpenCode Go), with live reload from the CLI and custom model support

[0.0.1]
> First version of the modern web interface (React + TypeScript + Vite), decoupled from the backend
> Initial setup wizard, multi-user login (ADMIN/USER), per-console library with filters/search, game page with real-time logs over SSE, resumable ROM uploads, settings and Docker export
