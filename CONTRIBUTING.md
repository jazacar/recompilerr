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

## Branches and Pull Requests

| Branch | Content | How changes get in |
|---|---|---|
| `develop` (default) | Next version | PRs, squash merged |
| `main` | Stable releases only | PR from `develop` (or a hotfix), with a merge commit |

1. Branch from `develop` (in your fork if you are an external contributor): `feat/...`, `fix/...`, `docs/...` or `chore/...`.
2. Open a PR against `develop`. It needs one approval, and `Server CI passed` and `Web CI passed` must be green.
3. Write a clear PR title: it becomes the commit message and the line in the release notes.

Keep PRs focused, include unit/UI tests using in-memory fakes (zero mocks), and never introduce hardcoded UI strings outside `src/i18n/*.json`. Do not change version numbers.

## Releases (Maintainers)

Server and web are versioned independently, and **the git tag is the only place where a version is written**.

### Release candidate (optional)

Go to **Releases → Draft a new release**, create the tag `server-vX.Y.Z-rc.1` (or `web-v...`) with `develop` as target, tick **Set as a pre-release** and publish. This builds `:X.Y.Z-rc.1` and leaves `:latest` untouched.

### Stable release

1. Open a PR from `develop` to `main` and merge it with **Create a merge commit**. Never squash it, or both branches would diverge.
2. Go to **Releases → Draft a new release** and create the tag `server-vX.Y.Z` (or `web-vX.Y.Z`) with `main` as target.
3. Choose the previous tag of the same package, press **Generate release notes**, review them (they list the PRs of both packages) and publish.

GitHub Actions runs the checks and publishes `:X.Y.Z` and `:latest`. Stable tags outside `main` and malformed versions are rejected.

### Hotfix

Branch from `main`, open the PR against `main`, release it, and then open a PR from `main` to `develop` merged with a merge commit.
