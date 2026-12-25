# syntax=docker/dockerfile:1

# Single source of truth for the Rust version across CI, builder and runtime stages.
# Keep in sync with the builder FROM tag below (Dependabot cannot parse ARG in FROM).
ARG RUST_VERSION=1.100.1
# Forwarded under a distinct name for the builder stage, because rust:*-bookworm sets ENV RUST_VERSION.
ARG EXPECTED_RUST_VERSION=${RUST_VERSION}

FROM rust:1.100.1-bookworm AS builder
ARG EXPECTED_RUST_VERSION
WORKDIR /app

# Fail fast if the builder image tag and RUST_VERSION drift (e.g. after a Dependabot PR)
RUN installed="$(rustc --version | awk '{print $2}')" \
    && if [ "${installed}" != "${EXPECTED_RUST_VERSION}" ]; then \
        echo "Expected builder rustc ${EXPECTED_RUST_VERSION}, got ${installed}" >&2; \
        exit 1; \
    fi

# Dependencies only, built against an empty crate: this layer is reused until Cargo.toml or Cargo.lock change
COPY Cargo.toml Cargo.lock ./
RUN mkdir src \
    && touch src/lib.rs \
    && echo 'fn main() {}' > src/main.rs \
    && cargo build --release --locked

COPY migrations ./migrations
COPY src ./src

# "touch": the copied files can be older than the empty crate, and Cargo would then keep the empty build
ARG APP_VERSION=""
RUN touch src/lib.rs src/main.rs \
    && APP_VERSION="${APP_VERSION}" cargo build --release --locked

FROM debian:bookworm-slim@sha256:8fc23199a66929a35c183c2592c022cd5a99f07fd512fc0e1b9cee4b7329fe2c AS runtime

ENV DEBIAN_FRONTEND=noninteractive

# Bumped weekly by CI (ISO week YYYY-Www) so Debian security updates are pulled on schedule;
# defaults to a static value so local builds reuse the cached apt layer.
ARG APT_CACHE_EPOCH=default

# Core native Linux, Steam Deck (Zen 2) & Windows x64 cross-compilation toolchains + runtime libs
RUN echo "APT cache epoch: ${APT_CACHE_EPOCH}" \
    && apt-get update \
    && apt-get upgrade -y --no-install-recommends \
    && apt-get install -y --no-install-recommends \
    build-essential \
    clang \
    lld \
    cmake \
    ninja-build \
    pkg-config \
    mingw-w64 \
    patchelf \
    libsdl2-dev \
    libvulkan-dev \
    libgl1-mesa-dev \
    libx11-dev \
    libxrandr-dev \
    libxi-dev \
    libwayland-dev \
    libxkbcommon-dev \
    libasound2-dev \
    libudev-dev \
    libzstd-dev \
    libssl-dev \
    python3 \
    python3-pip \
    git \
    curl \
    ca-certificates \
    util-linux \
    unzip \
    zip \
    p7zip-full \
    jq \
    file \
    xz-utils \
    tini \
    && rm -rf /var/lib/apt/lists/*

# Rust toolchain + Windows GNU cross-compilation target (for Rust-based Switch recompilers).
# Declared after apt-get so bumping RUST_VERSION reuses the apt layer above.
ENV RUSTUP_HOME=/usr/local/rustup \
    CARGO_HOME=/usr/local/cargo \
    PATH="/usr/local/cargo/bin:/usr/local/bin:${PATH}"

ARG RUST_VERSION
RUN curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs \
    | sh -s -- -y --no-modify-path --profile minimal --default-toolchain "${RUST_VERSION}" \
    && rustup target add x86_64-pc-windows-gnu \
    && rustc_ver="$(rustc --version | awk '{print $2}')" \
    && cargo_ver="$(cargo --version | awk '{print $2}')" \
    && echo "Installed rustc ${rustc_ver}, cargo ${cargo_ver}" \
    && if [ "${rustc_ver}" != "${RUST_VERSION}" ]; then \
        echo "Expected runtime rustc ${RUST_VERSION}, got ${rustc_ver}" >&2; \
        exit 1; \
    fi \
    && case "${cargo_ver}" in \
        "${RUST_VERSION}"|"${RUST_VERSION%.*}".*) ;; \
        *) echo "Expected runtime cargo ${RUST_VERSION%.*}.*, got ${cargo_ver}" >&2; exit 1 ;; \
    esac

# Official OpenCode CLI v2 (for AI discovery, recipe analysis & assisted compilation)
RUN curl -fsSL https://opencode.ai/v2/install | bash -s -- --no-modify-path \
    && mv /root/.opencode/bin/opencode /usr/local/bin/opencode \
    && chmod 755 /usr/local/bin/opencode \
    && opencode --version

WORKDIR /app

RUN mkdir -p /data/roms /data/builds /data/work/.opencode /data/covers /data/keys /data/logs

# Socket of the egress proxy (user 10002). New volumes copy the owner of this folder
RUN install -d -o 10002 -g 10002 -m 755 /run/recompilerr-egress

# Keep this as the last step that changes files: with --link, the layers above are reused without downloading them
COPY --link --from=builder /app/target/release/recompilerr-server /usr/local/bin/recompilerr-server

ARG APP_VERSION=""
LABEL org.opencontainers.image.title="recompilerr-server" \
      org.opencontainers.image.description="Self-hosted static recompilation server" \
      org.opencontainers.image.version="${APP_VERSION}"

VOLUME ["/data"]

ENV RECOMPILERR_HOST=0.0.0.0 \
    RECOMPILERR_PORT=8080 \
    RECOMPILERR_DATA_DIR=/data \
    RECOMPILERR_ROMS_DIR=/data/roms \
    RECOMPILERR_BUILDS_DIR=/data/builds \
    RECOMPILERR_WORK_DIR=/data/work \
    RECOMPILERR_BUILD_RUNNER=auto \
    RECOMPILERR_TRUSTED_PROXIES=recompilerr-web \
    RECOMPILERR_OPENCODE_MODEL=opencode/big-pickle \
    XDG_DATA_HOME=/data/work/.opencode/data \
    XDG_CONFIG_HOME=/data/work/.opencode/config \
    XDG_CACHE_HOME=/data/work/.opencode/cache \
    XDG_STATE_HOME=/data/work/.opencode/state \
    RUST_LOG=recompilerr_server=info,tower_http=info

EXPOSE 8080

HEALTHCHECK --interval=30s --timeout=5s --start-period=10s --retries=3 \
    CMD curl -fsS http://127.0.0.1:8080/api/v1/health || exit 1

# As PID 1, tini collects the build processes that lose their parent, which would stay as zombies
ENTRYPOINT ["/usr/bin/tini", "--", "/usr/local/bin/recompilerr-server"]
