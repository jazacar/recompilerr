#!/usr/bin/env bash
# Resolves the latest stable OpenCode CLI v2 release from anomalyco/opencode on GitHub,
# cross-checks SHA256SUMS against GitHub release asset digests, and updates
# recompilerr-server/Dockerfile in place (or prints status with --check).
#
# Usage:
#   .github/scripts/update-opencode.sh [--check] [--dockerfile <path>] [--version <2.x.y>]
set -euo pipefail

UPSTREAM_REPO="anomalyco/opencode"
AMD64_ASSET="opencode-linux-x64-baseline.tar.gz"
ARM64_ASSET="opencode-linux-arm64.tar.gz"
DOCKERFILE="recompilerr-server/Dockerfile"
CHECK_ONLY="false"
REQUESTED_VERSION=""

while [[ $# -gt 0 ]]; do
  case "$1" in
    --check)
      CHECK_ONLY="true"
      shift
      ;;
    --dockerfile)
      DOCKERFILE="${2:?Missing value for --dockerfile}"
      shift 2
      ;;
    --version)
      REQUESTED_VERSION="${2:?Missing value for --version}"
      REQUESTED_VERSION="${REQUESTED_VERSION#v}"
      shift 2
      ;;
    -h|--help)
      sed -n '2,7p' "$0" | sed 's/^# \{0,1\}//'
      exit 0
      ;;
    *)
      echo "Unknown option: $1" >&2
      exit 1
      ;;
  esac
done

fail() {
  echo "Error: $1" >&2
  exit 1
}

read_arg() {
  local key="$1"
  local file="$2"
  local val
  val="$(sed -n "s/^ARG ${key}=\([^[:space:]]*\)$/\1/p" "${file}" | head -n 1)"
  [[ -n "${val}" ]] || fail "Could not find ARG ${key} in ${file}"
  printf '%s' "${val}"
}

gh_curl() {
  local url="$1"
  local -a headers=(
    -H "Accept: application/vnd.github+json"
    -H "X-GitHub-Api-Version: 2022-11-28"
    -H "User-Agent: recompilerr-update-opencode"
  )
  if [[ -n "${GH_TOKEN:-}" ]]; then
    headers+=(-H "Authorization: Bearer ${GH_TOKEN}")
  fi
  curl --proto '=https' --tlsv1.2 -fsSL "${headers[@]}" "${url}"
}

emit_output() {
  if [[ -n "${GITHUB_OUTPUT:-}" ]]; then
    printf '%s=%s\n' "$1" "$2" >> "${GITHUB_OUTPUT}"
  fi
}

[[ -f "${DOCKERFILE}" ]] || fail "Dockerfile not found: ${DOCKERFILE}"

current_version="$(read_arg OPENCODE_VERSION "${DOCKERFILE}")"
current_sha_amd64="$(read_arg OPENCODE_SHA256_AMD64 "${DOCKERFILE}")"
current_sha_arm64="$(read_arg OPENCODE_SHA256_ARM64 "${DOCKERFILE}")"

if [[ -n "${REQUESTED_VERSION}" ]]; then
  [[ "${REQUESTED_VERSION}" =~ ^2\.[0-9]+\.[0-9]+$ ]] || fail "Version must match 2.x.y (got '${REQUESTED_VERSION}')"
  release_json="$(gh_curl "https://api.github.com/repos/${UPSTREAM_REPO}/releases/tags/v${REQUESTED_VERSION}")"
else
  releases_json="$(gh_curl "https://api.github.com/repos/${UPSTREAM_REPO}/releases?per_page=30")"
  latest_tag="$(
    jq -r '
      [.[]
        | select(.draft == false and .prerelease == false)
        | .tag_name
        | select(test("^v2\\.[0-9]+\\.[0-9]+$"))
      ] | .[]
    ' <<<"${releases_json}" | sort -V | tail -n 1
  )"
  [[ -n "${latest_tag}" ]] || fail "No stable v2.x.y release found in ${UPSTREAM_REPO}"
  release_json="$(jq -c --arg tag "${latest_tag}" '.[] | select(.tag_name == $tag)' <<<"${releases_json}" | head -n 1)"
fi

target_tag="$(jq -r '.tag_name // empty' <<<"${release_json}")"
[[ "${target_tag}" =~ ^v2\.[0-9]+\.[0-9]+$ ]] || fail "Unexpected release tag '${target_tag}'"
target_version="${target_tag#v}"

# Never downgrade automatically unless --version was explicitly requested.
if [[ -z "${REQUESTED_VERSION}" ]]; then
  highest="$(printf '%s\n%s\n' "${current_version}" "${target_version}" | sort -V | tail -n 1)"
  if [[ "${highest}" != "${target_version}" ]]; then
    fail "Latest fetched v2 release (${target_version}) is older than pinned version (${current_version})"
  fi
fi

sums_url="$(jq -r '.assets[] | select(.name == "SHA256SUMS") | .browser_download_url' <<<"${release_json}" | head -n 1)"
[[ -n "${sums_url}" ]] || fail "Release ${target_tag} does not include a SHA256SUMS asset"

sums_content="$(curl --proto '=https' --tlsv1.2 -fsSL "${sums_url}")"

extract_and_verify_sha() {
  local asset_name="$1"
  local sha_from_sums
  sha_from_sums="$(awk -v target="${asset_name}" '$2 == target { print $1; exit }' <<<"${sums_content}")"
  [[ "${sha_from_sums}" =~ ^[0-9a-f]{64}$ ]] || fail "Missing or invalid SHA-256 for ${asset_name} in SHA256SUMS"

  local api_digest
  api_digest="$(jq -r --arg name "${asset_name}" '.assets[] | select(.name == $name) | .digest // empty' <<<"${release_json}" | head -n 1)"
  if [[ -n "${api_digest}" ]]; then
    local sha_from_api="${api_digest#sha256:}"
    if [[ "${sha_from_api}" != "${sha_from_sums}" ]]; then
      fail "SHA-256 mismatch for ${asset_name}: SHA256SUMS=${sha_from_sums} vs GitHub API digest=${sha_from_api}"
    fi
  fi

  local asset_url
  asset_url="$(jq -r --arg name "${asset_name}" '.assets[] | select(.name == $name) | .browser_download_url // empty' <<<"${release_json}" | head -n 1)"
  [[ -n "${asset_url}" ]] || fail "Release ${target_tag} does not include ${asset_name}"

  printf '%s' "${sha_from_sums}"
}

target_sha_amd64="$(extract_and_verify_sha "${AMD64_ASSET}")"
target_sha_arm64="$(extract_and_verify_sha "${ARM64_ASSET}")"

emit_output "current_version" "${current_version}"
emit_output "latest_version" "${target_version}"
emit_output "sha256_amd64" "${target_sha_amd64}"
emit_output "sha256_arm64" "${target_sha_arm64}"

if [[ "${current_version}" == "${target_version}" \
   && "${current_sha_amd64}" == "${target_sha_amd64}" \
   && "${current_sha_arm64}" == "${target_sha_arm64}" ]]; then
  echo "OpenCode CLI is already up to date at v${current_version}."
  emit_output "updated" "false"
  exit 0
fi

echo "OpenCode CLI update available: v${current_version} -> v${target_version}"
echo "  ${AMD64_ASSET}: ${target_sha_amd64}"
echo "  ${ARM64_ASSET}: ${target_sha_arm64}"

if [[ "${CHECK_ONLY}" == "true" ]]; then
  emit_output "updated" "true"
  exit 0
fi

python3 - "${DOCKERFILE}" "${target_version}" "${target_sha_amd64}" "${target_sha_arm64}" <<'PY'
import pathlib
import re
import sys

path = pathlib.Path(sys.argv[1])
version, sha_amd64, sha_arm64 = sys.argv[2], sys.argv[3], sys.argv[4]
text = path.read_text(encoding="utf-8")

replacements = [
    ("OPENCODE_VERSION", version),
    ("OPENCODE_SHA256_AMD64", sha_amd64),
    ("OPENCODE_SHA256_ARM64", sha_arm64),
]

for key, value in replacements:
    pattern = re.compile(rf"^ARG {re.escape(key)}=\S+$", re.MULTILINE)
    text, count = pattern.subn(f"ARG {key}={value}", text)
    if count != 1:
        raise SystemExit(f"Expected exactly 1 ARG {key} line in {path}, found {count}")

path.write_text(text, encoding="utf-8")
PY

emit_output "updated" "true"
echo "Updated ${DOCKERFILE} to OpenCode CLI v${target_version}."
