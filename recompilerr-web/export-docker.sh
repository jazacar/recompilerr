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
Uso: ./export-docker.sh [opciones]

Lee la versión (x.x.x) desde ./VERSION, la sincroniza con package.json,
construye la imagen Docker etiquetada con esa versión + latest, y la exporta
como archivo .tar.gz en ./dist-docker/ listo para copiar a tu servidor/VM.

Opciones:
  --platform <arch>   Plataforma destino (default: linux/amd64; usa "native" para la del host)
  --api-url <url>     URL base de backend opcional (VITE_API_BASE_URL; vacío usa proxy /api/)
  --push <prefijo>    Publica en un registro en lugar de exportar .tar.gz (ej. ghcr.io/miusuario)
  --no-tar            Solo deja la imagen cargada en Docker local (sin crear .tar.gz)
  --dry-run           Valida VERSION, sincroniza package.json y muestra los comandos sin ejecutar Docker
  -h, --help          Muestra esta ayuda
EOF
}

while [[ $# -gt 0 ]]; do
  case "$1" in
    --platform)
      PLATFORM="${2:?Falta el valor para --platform}"
      shift 2
      ;;
    --api-url)
      API_URL="${2:?Falta el valor para --api-url}"
      shift 2
      ;;
    --push)
      PUSH_PREFIX="${2:?Falta el valor para --push (ej. ghcr.io/usuario)}"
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
      echo "Opción desconocida: $1" >&2
      usage >&2
      exit 1
      ;;
  esac
done

if [[ ! -f "VERSION" ]]; then
  echo "Error: no se encontró el fichero ./VERSION" >&2
  exit 1
fi

VERSION="$(tr -d '[:space:]' < VERSION)"
if [[ ! "$VERSION" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]; then
  echo "Error: VERSION debe tener formato semver x.x.x (ej. 1.0.0). Valor actual: '$VERSION'" >&2
  exit 1
fi

echo "==> Versión detectada en VERSION: $VERSION"

# Sincronizar "version" en package.json manteniendo el formato original
node -e '
const fs = require("node:fs");
const ver = process.argv[1];
const pkg = JSON.parse(fs.readFileSync("package.json", "utf8"));
pkg.version = ver;
fs.writeFileSync("package.json", JSON.stringify(pkg, null, 2) + "\n");
' "$VERSION"

echo "==> package.json sincronizado a \"version\": \"$VERSION\""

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
  echo "Error: Docker no está instalado o no está en el PATH." >&2
  echo "Instala Docker Desktop / OrbStack / Colima en tu Mac o ejecuta este script en tu VM con Docker." >&2
  exit 1
fi

if ! docker info >/dev/null 2>&1; then
  if command -v colima >/dev/null 2>&1; then
    echo "==> Arrancando Colima (daemon Docker)..."
    colima start --cpu 4 --memory 4 --disk 60 --vm-type=vz --vz-rosetta 2>/dev/null || colima start --cpu 4 --memory 4 --disk 60
  else
    echo "Error: el daemon de Docker no está arrancado. Ábrelo e inténtalo de nuevo." >&2
    exit 1
  fi
fi

echo "==> Construyendo imagen Docker ($TAG_VER, plataforma: $PLATFORM)..."
"${BUILD_CMD[@]}"

if [[ "$EXPORT_TAR" == "true" ]]; then
  mkdir -p dist-docker
  OUT_FILE="dist-docker/${IMAGE_NAME}-${VERSION}-${ARCH_SLUG}.tar.gz"
  echo "==> Exportando contenedor a $OUT_FILE ..."
  docker save "$TAG_VER" "$TAG_LATEST" | gzip > "$OUT_FILE"
  echo ""
  echo "OK — Imagen exportada correctamente:"
  echo "  Archivo : $SCRIPT_DIR/$OUT_FILE"
  echo "  Tags    : $TAG_VER , $TAG_LATEST"
  echo "  En tu VM: docker load -i $(basename "$OUT_FILE")"
elif [[ -n "$PUSH_PREFIX" ]]; then
  echo ""
  echo "OK — Imagen publicada en registro:"
  echo "  $TAG_VER"
  echo "  $TAG_LATEST"
else
  echo ""
  echo "OK — Imagen construida en Docker local:"
  echo "  $TAG_VER"
  echo "  $TAG_LATEST"
fi
