#!/usr/bin/env bash
# Tests of update-opencode.sh. No network: fake-curl.sh serves the files in fixtures/, and
# every test works on a temporary copy of them and of recompilerr-server/Dockerfile.
#
# Usage: .github/scripts/tests/update-opencode.test.sh
set -uo pipefail

tests_dir="$(cd "$(dirname "$0")" && pwd)"
repo_root="$(cd "${tests_dir}/../../.." && pwd)"
script="${repo_root}/.github/scripts/update-opencode.sh"

sha_of() {
  printf "$1%.0s" {1..64}
}

# Checksums of the two releases in fixtures/
old_amd64="$(sha_of a)"
old_arm64="$(sha_of b)"
new_amd64="$(sha_of c)"
new_arm64="$(sha_of d)"

assert_eq() {
  [[ "$1" == "$2" ]] && return 0
  echo "$3: expected '$2', got '$1'"
  return 1
}

assert_contains() {
  grep -qF -- "$2" "$1" && return 0
  echo "'$2' not found in ${1##*/}:"
  cat "$1"
  return 1
}

# Sets the three ARG lines of the Dockerfile copy, whatever the real pin is
pin() {
  sed -i \
    -e "s/^ARG OPENCODE_VERSION=.*/ARG OPENCODE_VERSION=$1/" \
    -e "s/^ARG OPENCODE_SHA256_AMD64=.*/ARG OPENCODE_SHA256_AMD64=$2/" \
    -e "s/^ARG OPENCODE_SHA256_ARM64=.*/ARG OPENCODE_SHA256_ARM64=$3/" \
    "${dockerfile}"
}

setup() {
  mkdir -p "${work}/bin" "${work}/recompilerr-server"
  cp -r "${tests_dir}/fixtures" "${work}/fixtures"
  cp "${tests_dir}/fake-curl.sh" "${work}/bin/curl"
  chmod +x "${work}/bin/curl"
  dockerfile="${work}/recompilerr-server/Dockerfile"
  cp "${repo_root}/recompilerr-server/Dockerfile" "${dockerfile}"
  pin 2.9.0 "${old_amd64}" "${old_arm64}"
  : > "${work}/curl.log"
  : > "${work}/github_output"
}

# Runs the script from a fake repository root, as update-opencode.yml does.
# Sets "status"; the log is in ${work}/log and the step outputs in ${work}/github_output.
run_updater() {
  cp "${dockerfile}" "${work}/Dockerfile.before"
  status=0
  (
    cd "${work}" &&
      env -u GH_TOKEN \
        PATH="${work}/bin:${PATH}" \
        FIXTURES_DIR="${work}/fixtures" \
        CURL_LOG="${work}/curl.log" \
        GITHUB_OUTPUT="${work}/github_output" \
        bash "${script}" "$@"
  ) > "${work}/log" 2>&1 || status=$?
}

output() {
  sed -n "s/^$1=//p" "${work}/github_output"
}

assert_untouched() {
  cmp "${work}/Dockerfile.before" "${dockerfile}" && return 0
  echo "The Dockerfile changed"
  return 1
}

# Every line but the three ARG ones must stay as it was
assert_pinned() {
  cp "${dockerfile}" "${work}/Dockerfile.actual"
  cp "${work}/Dockerfile.before" "${dockerfile}"
  pin "$1" "$2" "$3"
  diff "${dockerfile}" "${work}/Dockerfile.actual"
}

assert_succeeds() {
  assert_eq "${status}" 0 "exit status" && return 0
  cat "${work}/log"
  return 1
}

assert_fails_with() {
  assert_eq "${status}" 1 "exit status"
  assert_contains "${work}/log" "$1"
  assert_untouched
  assert_eq "$(output updated)" "" "updated output"
}

# Edits the releases fixture with a jq filter
edit_releases() {
  jq "$1" "${work}/fixtures/releases.json" > "${work}/releases.tmp"
  mv "${work}/releases.tmp" "${work}/fixtures/releases.json"
}

test_does_nothing_when_already_current() {
  pin 2.10.0 "${new_amd64}" "${new_arm64}"
  run_updater
  assert_succeeds
  assert_contains "${work}/log" "already up to date at v2.10.0"
  assert_eq "$(output updated)" false "updated output"
  assert_untouched
}

test_check_reports_that_the_pin_is_current() {
  pin 2.10.0 "${new_amd64}" "${new_arm64}"
  run_updater --check
  assert_succeeds
  assert_contains "${work}/log" "already up to date at v2.10.0"
  assert_eq "$(output updated)" false "updated output"
  assert_untouched
}

test_help_prints_the_usage_and_does_nothing_else() {
  run_updater --help
  assert_succeeds
  assert_contains "${work}/log" "Usage:"
  assert_contains "${work}/log" "[--check] [--dockerfile <path>] [--version <2.x.y>]"
  assert_eq "$(cat "${work}/curl.log")" "" "requests"
  assert_eq "$(cat "${work}/github_output")" "" "step outputs"
  assert_untouched
}

test_bumps_the_version_and_every_checksum() {
  run_updater
  assert_succeeds
  assert_pinned 2.10.0 "${new_amd64}" "${new_arm64}"
  assert_eq "$(output updated)" true "updated output"
  assert_eq "$(output current_version)" 2.9.0 "current_version output"
  assert_eq "$(output latest_version)" 2.10.0 "latest_version output"
  assert_eq "$(output sha256_amd64)" "${new_amd64}" "sha256_amd64 output"
  assert_eq "$(output sha256_arm64)" "${new_arm64}" "sha256_arm64 output"
}

test_updates_a_stale_checksum_of_the_same_version() {
  pin 2.10.0 "${new_amd64}" "${old_arm64}"
  run_updater
  assert_succeeds
  assert_pinned 2.10.0 "${new_amd64}" "${new_arm64}"
  assert_eq "$(output updated)" true "updated output"
}

test_updates_the_file_given_with_dockerfile() {
  dockerfile="${work}/Dockerfile.other"
  cp "${work}/recompilerr-server/Dockerfile" "${dockerfile}"
  run_updater --dockerfile "${dockerfile}"
  assert_succeeds
  assert_pinned 2.10.0 "${new_amd64}" "${new_arm64}"
  grep -qx "ARG OPENCODE_VERSION=2.9.0" "${work}/recompilerr-server/Dockerfile"
}

test_check_reports_the_update_without_writing() {
  run_updater --check
  assert_succeeds
  assert_eq "$(output updated)" true "updated output"
  assert_eq "$(output latest_version)" 2.10.0 "latest_version output"
  assert_untouched
}

# The fixture has a draft, a prerelease, a v3 and a suffixed tag, all higher than 2.10.0,
# and 2.9.0 sorts after 2.10.0 as text.
test_picks_the_highest_stable_v2_release() {
  run_updater --check
  assert_succeeds
  assert_eq "$(output latest_version)" 2.10.0 "latest_version output"
}

test_fails_without_a_stable_v2_release() {
  edit_releases 'map(select(.tag_name != "v2.9.0" and .tag_name != "v2.10.0"))'
  run_updater
  assert_fails_with "No stable v2.x.y release found"
}

test_fails_on_an_amd64_checksum_mismatch() {
  sed -i "s/^${new_amd64}/$(sha_of f)/" "${work}/fixtures/SHA256SUMS-2.10.0"
  run_updater
  assert_fails_with "SHA-256 mismatch for opencode-linux-x64-baseline.tar.gz"
}

test_fails_on_an_arm64_checksum_mismatch() {
  sed -i "s/^${new_arm64}/$(sha_of f)/" "${work}/fixtures/SHA256SUMS-2.10.0"
  run_updater
  assert_fails_with "SHA-256 mismatch for opencode-linux-arm64.tar.gz"
}

test_fails_when_sha256sums_misses_an_asset() {
  sed -i '/opencode-linux-arm64/d' "${work}/fixtures/SHA256SUMS-2.10.0"
  run_updater
  assert_fails_with "Missing or invalid SHA-256 for opencode-linux-arm64.tar.gz"
}

test_fails_when_the_release_has_no_sha256sums() {
  edit_releases 'map(.assets |= map(select(.name != "SHA256SUMS")))'
  run_updater
  assert_fails_with "does not include a SHA256SUMS asset"
}

test_refuses_to_downgrade() {
  pin 2.11.0 "${old_amd64}" "${old_arm64}"
  run_updater
  assert_fails_with "Latest fetched v2 release (2.10.0) is older than pinned version (2.11.0)"
}

test_downgrades_to_a_requested_version() {
  pin 2.10.0 "${new_amd64}" "${new_arm64}"
  run_updater --version v2.9.0
  assert_succeeds
  assert_pinned 2.9.0 "${old_amd64}" "${old_arm64}"
}

test_rejects_a_requested_version_outside_v2() {
  run_updater --version 3.0.0
  assert_fails_with "Version must match 2.x.y"
  assert_eq "$(cat "${work}/curl.log")" "" "requests"
}

test_writes_nothing_when_an_arg_line_is_duplicated() {
  echo "ARG OPENCODE_SHA256_ARM64=${old_arm64}" >> "${dockerfile}"
  run_updater
  assert_fails_with "Expected exactly 1 ARG OPENCODE_SHA256_ARM64 line"
}

run_root="$(mktemp -d)"
trap 'rm -rf "${run_root}"' EXIT

passed=0
failed=0
for name in $(declare -F | awk '$3 ~ /^test_/ { print $3 }'); do
  work="${run_root}/${name}"
  # Not inside an "if": that would turn off "set -e" for the whole test
  (
    set -e
    setup
    "${name}"
  ) > "${work}.log" 2>&1
  result=$?
  if [[ "${result}" -eq 0 ]]; then
    echo "ok   ${name}"
    passed=$((passed + 1))
  else
    echo "FAIL ${name}"
    sed 's/^/     /' "${work}.log"
    failed=$((failed + 1))
  fi
done

echo "${passed} passed, ${failed} failed"
[[ "${failed}" -eq 0 && "${passed}" -gt 0 ]]
