#!/usr/bin/env bash
set -euo pipefail

export PATH="/opt/homebrew/bin:/usr/local/bin:$PATH"

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
cd "$SCRIPT_DIR"

IMAGE_NAME="recompilerr-web"
PLATFORM="${DOCKER_PLATFORM:-linux/amd64}"
PUSH_PREFIX=""
API_URL=""
EXPORT_TAR="true"
DRY_RUN="false"

usage() {
  cat <<'EOF'
Usage: ./export-docker.sh [options]

Reads the version (x.x.x) from ./VERSION, syncs it to package.json,
builds the Docker image tagged with that version + latest, and exports it
as a .tar.gz file in ./dist-docker/, ready to copy to your server/VM.

Options:
  --platform <arch>   Target platform (default: linux/amd64; use "native" for the host's)
  --api-url <url>     Optional backend base URL (VITE_API_BASE_URL; empty uses the /api/ proxy)
  --push <prefix>     Publish to a registry instead of exporting .tar.gz (e.g. ghcr.io/myuser)
  --no-tar            Only load the image into local Docker (no .tar.gz)
  --dry-run           Validate VERSION, sync package.json and show the commands without running Docker
  -h, --help          Show this help
EOF
}

while [[ $# -gt 0 ]]; do
  case "$1" in
    --platform)
      PLATFORM="${2:?Missing value for --platform}"
      shift 2
      ;;
    --api-url)
      API_URL="${2:?Missing value for --api-url}"
      shift 2
      ;;
    --push)
      PUSH_PREFIX="${2:?Missing value for --push (e.g. ghcr.io/user)}"
      EXPORT_TAR="false"
      shift 2
      ;;
    --no-tar)
      EXPORT_TAR="false"
      shift
      ;;
    --dry-run)
      DRY_RUN="true"
      shift
      ;;
    -h|--help)
      usage
      exit 0
      ;;
    *)
      echo "Unknown option: $1" >&2
      usage >&2
      exit 1
      ;;
  esac
done

if [[ ! -f "VERSION" ]]; then
  echo "Error: ./VERSION file not found" >&2
  exit 1
fi

VERSION="$(tr -d '[:space:]' < VERSION)"
if [[ ! "$VERSION" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]; then
  echo "Error: VERSION must use the semver format x.x.x (e.g. 1.0.0). Current value: '$VERSION'" >&2
  exit 1
fi

echo "==> Version found in VERSION: $VERSION"

# Sync "version" in package.json, keeping the original format
node -e '
const fs = require("node:fs");
const ver = process.argv[1];
const pkg = JSON.parse(fs.readFileSync("package.json", "utf8"));
pkg.version = ver;
fs.writeFileSync("package.json", JSON.stringify(pkg, null, 2) + "\n");
' "$VERSION"

echo "==> package.json synced to \"version\": \"$VERSION\""

if [[ -n "$PUSH_PREFIX" ]]; then
  PUSH_PREFIX="${PUSH_PREFIX%/}"
  TAG_VER="${PUSH_PREFIX}/${IMAGE_NAME}:${VERSION}"
  TAG_LATEST="${PUSH_PREFIX}/${IMAGE_NAME}:latest"
else
  TAG_VER="${IMAGE_NAME}:${VERSION}"
  TAG_LATEST="${IMAGE_NAME}:latest"
fi

PLATFORM_ARGS=()
ARCH_SLUG="native"
if [[ "$PLATFORM" != "native" ]]; then
  PLATFORM_ARGS=(--platform "$PLATFORM")
  ARCH_SLUG="${PLATFORM//\//-}"
fi

BUILD_CMD=(
  docker buildx build
  "${PLATFORM_ARGS[@]}"
  --build-arg "APP_VERSION=${VERSION}"
  --build-arg "VITE_API_BASE_URL=${API_URL}"
  -t "$TAG_VER"
  -t "$TAG_LATEST"
)

if [[ -n "$PUSH_PREFIX" ]]; then
  BUILD_CMD+=(--push .)
else
  BUILD_CMD+=(--load .)
fi

if [[ "$DRY_RUN" == "true" ]]; then
  echo "[dry-run] ${BUILD_CMD[*]}"
  if [[ "$EXPORT_TAR" == "true" ]]; then
    echo "[dry-run] docker save \"$TAG_VER\" \"$TAG_LATEST\" | gzip > \"dist-docker/${IMAGE_NAME}-${VERSION}-${ARCH_SLUG}.tar.gz\""
  fi
  exit 0
fi

if ! command -v docker >/dev/null 2>&1; then
  echo "Error: Docker is not installed or not in PATH." >&2
  echo "Install Docker Desktop / OrbStack / Colima on your Mac, or run this script on a VM with Docker." >&2
  exit 1
fi

if ! docker info >/dev/null 2>&1; then
  if command -v colima >/dev/null 2>&1; then
    echo "==> Starting Colima (Docker daemon)..."
    colima start --cpu 4 --memory 4 --disk 60 --vm-type=vz --vz-rosetta 2>/dev/null || colima start --cpu 4 --memory 4 --disk 60
  else
    echo "Error: the Docker daemon is not running. Start it and try again." >&2
    exit 1
  fi
fi

echo "==> Building Docker image ($TAG_VER, platform: $PLATFORM)..."
"${BUILD_CMD[@]}"

if [[ "$EXPORT_TAR" == "true" ]]; then
  mkdir -p dist-docker
  OUT_FILE="dist-docker/${IMAGE_NAME}-${VERSION}-${ARCH_SLUG}.tar.gz"
  echo "==> Exporting image to $OUT_FILE ..."
  docker save "$TAG_VER" "$TAG_LATEST" | gzip > "$OUT_FILE"
  echo ""
  echo "OK — Image exported successfully:"
  echo "  File      : $SCRIPT_DIR/$OUT_FILE"
  echo "  Tags      : $TAG_VER , $TAG_LATEST"
  echo "  On your VM: docker load -i $(basename "$OUT_FILE")"
elif [[ -n "$PUSH_PREFIX" ]]; then
  echo ""
  echo "OK — Image published to registry:"
  echo "  $TAG_VER"
  echo "  $TAG_LATEST"
else
  echo ""
  echo "OK — Image built in local Docker:"
  echo "  $TAG_VER"
  echo "  $TAG_LATEST"
fi
