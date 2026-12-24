# Security Policy

## Supported Versions

Only the latest release tags (`server-v*` and `web-v*`) on the `main` branch receive security fixes.

## Security Design Highlights

- **Passwords & Auth**: Argon2id password hashing, signed JWT authentication, RBAC (`ADMIN` / `USER`).
- **Cloud Storage Encryption**: All `.zip` archives uploaded to or stored on cloud providers use streaming **WinZip AES-256** encryption protected by the administrator's global ZIP password.
- **Secrets Storage**: API tokens (OpenCode, GitHub) and OAuth2 secrets/refresh tokens are persisted outside the serialized public settings blob and are always masked in API responses and OpenAPI schemas.
- **Deployment Recommendation**: Recompilerr is designed to run on a private LAN or mesh VPN (such as Nebula, Tailscale, or WireGuard) behind a reverse proxy when accessed remotely.

## Reporting a Vulnerability

Please **do not** open a public GitHub issue for security vulnerabilities.
Instead, use GitHub's **Security → Advisories → Report a vulnerability** feature on this repository so maintainers can coordinate a fix before public disclosure.
