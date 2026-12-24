# Contributing to Recompilerr

Thank you for your interest in contributing to **Recompilerr**!

By participating, you agree to follow our [Code of Conduct](CODE_OF_CONDUCT.md).

## Strict Legal Policy

Never commit, link, or reference copyrighted game dumps, ROMs, firmware, or console decryption keys in code, tests, issues, or pull requests. All test fixtures must use synthetic placeholder payloads.

## Monorepo Architecture

Recompilerr keeps backend and frontend strictly decoupled over REST (`/api/v1/*`) + SSE:

- `recompilerr-server/` — Rust (Axum + SQLx SQLite). Read [`recompilerr-server/AGENTS.md`](recompilerr-server/AGENTS.md) for architecture conventions.
- `recompilerr-web/` — React 19 + TypeScript + Vite. Read [`recompilerr-web/AGENTS.md`](recompilerr-web/AGENTS.md) for architecture conventions.

### Great First Contributions

- **New Cloud Providers**: implement `CloudStorageProvider` in `recompilerr-server/src/engine/cloud/` (e.g., Dropbox, OneDrive, Nextcloud WebDAV, S3-compatible).
- **New Console Adapters**: implement `ConsoleAdapter` in `recompilerr-server/src/engine/console/` (e.g., N64Recomp, XenonRecomp / Xbox 360).
- **Target OS Improvements**: macOS Apple Silicon packaging, SteamOS / Linux portability refinements.
- **Translations & Accessibility**: additional languages under `recompilerr-web/src/i18n/`.

## Local Verification (Required Before Opening a PR)

### Backend (`recompilerr-server`)
```bash
cd recompilerr-server
cargo clippy --all-targets -- -D warnings
cargo test
```

### Frontend (`recompilerr-web`)
```bash
cd recompilerr-web
npm ci
npm run typecheck
npm test
npm run build
```

## Versioning & Changelog

- Each package manages its own `VERSION` (`x.x.x`) and `CHANGELOG.md`.
- Keep PRs focused, include unit/UI tests using in-memory fakes (zero mocks), and never introduce hardcoded UI strings outside `src/i18n/*.json`.
