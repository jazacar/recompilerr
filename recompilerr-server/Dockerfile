# syntax=docker/dockerfile:1

FROM rust:1.100.1-bookworm AS builder
WORKDIR /app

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

# Shader compilers and Vulkan files newer than the ones of Debian 12, which do not know the extensions
# that current projects use. Built here, so that programs linked with them need no newer glibc.
# The commits of glslang and SPIRV-* are the ones in the DEPS file of that shaderc version.
FROM debian:bookworm-slim AS graphics

RUN apt-get update && apt-get install -y --no-install-recommends \
    g++ \
    cmake \
    ninja-build \
    pkg-config \
    python3 \
    libx11-dev \
    libxcb1-dev \
    libxrandr-dev \
    libwayland-dev \
    && rm -rf /var/lib/apt/lists/*

# A full commit is also the checksum of its files
# shaderc v2026.5
ADD https://github.com/google/shaderc.git#a990be083b48bd2357fe0c2db553ca92ac125494 /src/shaderc
ADD https://github.com/KhronosGroup/glslang.git#d1af4663be4afac702c852479b233a93272165b9 /src/shaderc/third_party/glslang
ADD https://github.com/KhronosGroup/SPIRV-Tools.git#bae21b0eccf2959ae63addd37723403a30eb1070 /src/shaderc/third_party/spirv-tools
ADD https://github.com/KhronosGroup/SPIRV-Headers.git#fb1379425b16e58dcbdda7be0f8604a7f5cdce78 /src/shaderc/third_party/spirv-headers
# Vulkan SDK 1.4.370.0
ADD https://github.com/KhronosGroup/Vulkan-Headers.git#ca4ece43971296ea761ab4d80425b2bdc142db71 /src/vulkan-headers
ADD https://github.com/KhronosGroup/Vulkan-Loader.git#664d675319b3b59671709f9af46563ac65a51e6b /src/vulkan-loader

RUN set -eu; \
    export DESTDIR=/out; \
    build() { \
        source="$1"; shift; \
        cmake -S "/src/${source}" -B "/build/${source}" -G Ninja -DCMAKE_BUILD_TYPE=Release \
            -DCMAKE_INSTALL_PREFIX=/usr/local -DCMAKE_INSTALL_LIBDIR=lib "$@"; \
        cmake --build "/build/${source}"; \
        cmake --install "/build/${source}" --strip; \
    }; \
    build vulkan-headers; \
    build vulkan-loader -DBUILD_TESTS=OFF -DCMAKE_PREFIX_PATH=/out/usr/local; \
    build shaderc -DSHADERC_SKIP_TESTS=ON -DSHADERC_SKIP_EXAMPLES=ON -DSPIRV_SKIP_TESTS=ON; \
    cmake -S /src/shaderc/third_party/spirv-headers -B /build/spirv-headers -G Ninja \
        -DCMAKE_INSTALL_PREFIX=/usr/local; \
    cmake --install /build/spirv-headers

FROM debian:bookworm-slim AS runtime

ENV DEBIAN_FRONTEND=noninteractive

# Core native Linux, Steam Deck (Zen 2) & Windows x64 cross-compilation toolchains + runtime libs,
# and a virtual display that draws on the CPU, to start the finished games (tools/try-start.py). Its Mesa
# comes from the backports of Debian 12, which use the same glibc: the usual one is of 2022 and lacks
# Vulkan 1.4. The "-dev" packages keep the version of their libraries
RUN echo "deb http://deb.debian.org/debian bookworm-backports main" > /etc/apt/sources.list.d/backports.list \
    && apt-get update && apt-get upgrade -y --no-install-recommends && apt-get install -y --no-install-recommends \
    mesa-vulkan-drivers/bookworm-backports \
    libgl1-mesa-dri/bookworm-backports \
    libglx-mesa0/bookworm-backports \
    libegl-mesa0/bookworm-backports \
    libgbm-dev/bookworm-backports \
    libdrm-dev/bookworm-backports \
    libegl1 \
    libgles2 \
    xvfb \
    build-essential \
    clang \
    lld \
    cmake \
    ninja-build \
    pkg-config \
    mingw-w64 \
    patchelf \
    libsdl2-dev \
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
# Pinned explicitly so toolchain updates are visible in Git and reproducible across cache evictions.
ARG RUST_VERSION=1.101.0
ENV RUSTUP_HOME=/usr/local/rustup \
    CARGO_HOME=/usr/local/cargo \
    PATH="/usr/local/cargo/bin:/usr/local/bin:${PATH}"

RUN curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs \
    | sh -s -- -y --no-modify-path --profile minimal --default-toolchain "${RUST_VERSION}" \
    && rustup target add x86_64-pc-windows-gnu \
    && installed_rustc="$(rustc --version)" \
    && echo "Installed Rust toolchain: ${installed_rustc} / $(cargo --version)" \
    && case "${installed_rustc}" in \
        "rustc ${RUST_VERSION} "*) ;; \
        *) echo "Rust version mismatch: expected ${RUST_VERSION}, got ${installed_rustc}" >&2; exit 1 ;; \
       esac

# Before the older files of Debian for the compilers, pkg-config, CMake and the dynamic linker
COPY --link --from=graphics /out/usr/local /usr/local
RUN ldconfig

# Official OpenCode CLI v2 (for AI discovery, recipe analysis & assisted compilation).
# Pinned to an exact release archive + SHA-256 from anomalyco/opencode GitHub Releases
# (updated by .github/workflows/update-opencode.yml). Uses linux-x64-baseline on amd64
# so the image also runs on x86-64 hosts and VMs without AVX2.
ARG TARGETARCH
ARG OPENCODE_VERSION=2.6.7
ARG OPENCODE_SHA256_AMD64=528ca8f31e1260ac12e3a1898227637fec5254fd0286f0b56dbe740b8ba87217
ARG OPENCODE_SHA256_ARM64=0dfa90d9c80b232d017b6d14432306e47ed491eb9e99efdf2a8c2b4e261ee184

RUN set -eu; \
    test -n "${OPENCODE_VERSION}"; \
    arch="${TARGETARCH:-$(dpkg --print-architecture)}"; \
    case "${arch}" in \
        amd64) asset="opencode-linux-x64-baseline.tar.gz"; sha256="${OPENCODE_SHA256_AMD64}" ;; \
        arm64) asset="opencode-linux-arm64.tar.gz"; sha256="${OPENCODE_SHA256_ARM64}" ;; \
        *) echo "Unsupported target architecture for OpenCode CLI: ${arch}" >&2; exit 1 ;; \
    esac; \
    test -n "${sha256}"; \
    curl --proto '=https' --tlsv1.2 -fsSL \
        "https://github.com/anomalyco/opencode/releases/download/v${OPENCODE_VERSION}/${asset}" \
        -o /tmp/opencode.tar.gz; \
    echo "${sha256}  /tmp/opencode.tar.gz" | sha256sum -c -; \
    tar -xzf /tmp/opencode.tar.gz -C /tmp opencode; \
    install -m 755 /tmp/opencode /usr/local/bin/opencode; \
    rm -f /tmp/opencode /tmp/opencode.tar.gz; \
    installed="$(opencode --version)"; \
    echo "${installed}"; \
    installed="${installed##* }"; \
    installed="${installed#v}"; \
    test "${installed}" = "${OPENCODE_VERSION}"

WORKDIR /app

RUN mkdir -p /data/roms /data/builds /data/work/.opencode /data/covers /data/keys /data/logs

# Socket of the egress proxy (user 10002). New volumes copy the owner of this folder
RUN install -d -o 10002 -g 10002 -m 755 /run/recompilerr-egress

# Ship built-in translation dictionaries for /api/v1/i18n/*
COPY i18n /app/i18n

COPY --chmod=755 tools/try-start.py /usr/local/bin/recompilerr-try-start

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
