#!/usr/bin/env bash
# Stands in for curl in update-opencode.test.sh: serves the files of FIXTURES_DIR and never
# opens a connection. Any other URL fails like an HTTP error of "curl -f".
set -euo pipefail

releases="${FIXTURES_DIR:?}/releases.json"
url="${!#}"
echo "${url}" >> "${CURL_LOG:?}"

case "${url}" in
  "https://api.github.com/repos/anomalyco/opencode/releases?per_page=30")
    cat "${releases}"
    ;;
  https://api.github.com/repos/anomalyco/opencode/releases/tags/*)
    jq -e --arg tag "${url##*/}" '.[] | select(.tag_name == $tag)' "${releases}" || exit 22
    ;;
  https://downloads.invalid/v*/SHA256SUMS)
    tag="${url%/SHA256SUMS}"
    cat "${FIXTURES_DIR}/SHA256SUMS-${tag##*/v}"
    ;;
  *)
    echo "fake curl: no fixture for ${url}" >&2
    exit 22
    ;;
esac
