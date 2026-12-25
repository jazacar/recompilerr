# Security Policy

## Supported Versions

Only the latest release tags (`server-v*` and `web-v*`) on the `main` branch receive security fixes.

## Security Design Highlights

- **Passwords & Auth**: Argon2id password hashing, signed JWT authentication, RBAC (`ADMIN` / `USER`).
- **Login Limit**: Failed logins are limited by client address, and by address and username, with delays that double up to 15 minutes. The counters are in memory, so a restart clears them. They slow down password guessing from a few addresses, not a distributed attack. Behind a reverse proxy, set [`RECOMPILERR_TRUSTED_PROXIES`](README.md#login-limit-and-client-addresses).
- **Cloud Storage Encryption**: All `.zip` archives uploaded to or stored on cloud providers use streaming **WinZip AES-256** encryption protected by the administrator's global ZIP password.
- **Secrets Storage**: API tokens (OpenCode, GitHub) and OAuth2 secrets/refresh tokens are persisted outside the serialized public settings blob and are always masked in API responses and OpenAPI schemas.
- **Deployment Recommendation**: Recompilerr is designed to run on a private LAN or mesh VPN (such as Nebula, Tailscale, or WireGuard) behind a reverse proxy when accessed remotely.

## Builds Run Third-Party Code

Recompilerr clones and compiles third-party repositories. **Their build scripts are not sandboxed from the server** in the default local mode: they run in the same container, as the same user (`root` in the official image).

- A malicious repository could read anything under `/data`, including the database, `jwt.secret`, stored API tokens, console keys and game backups.
- The GitHub token and `RECOMPILERR_JWT_SECRET` are not passed to build processes as environment variables. This reduces accidental exposure but is not isolation, because both can also be stored under `/data`.
- The OpenCode token is passed to the build agent, which needs it to work. Use a dedicated token that you can revoke.
- Mounting `/var/run/docker.sock` effectively gives the server container root access to the host.

Review the selected repository before building it, use a GitHub token with minimal permissions, and run Recompilerr on a machine or VM without other sensitive data.

## Reporting a Vulnerability

Please **do not** open a public GitHub issue for security vulnerabilities.
Instead, use GitHub's **Security → Advisories → Report a vulnerability** feature on this repository so maintainers can coordinate a fix before public disclosure.
