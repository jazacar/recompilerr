#!/usr/bin/env bash
# Decides which version and image tags a release workflow publishes. Needs the full git history.
#
#   develop branch                   -> next
#   <component>-vX.Y.Z-rc.N tag      -> X.Y.Z-rc.N          (commit must be in develop or main)
#   <component>-vX.Y.Z tag           -> X.Y.Z, plus latest  (commit must be in main)
#
# "latest" only moves when the tag is the highest stable version, so patching an old one is safe.
set -euo pipefail

component="${1:?Usage: resolve-release.sh <server|web>}"
ref="${GITHUB_REF:?}"
sha="${GITHUB_SHA:?}"
prefix="refs/tags/${component}-v"
stable='^(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)$'
candidate='^(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)-rc\.[1-9][0-9]*$'

fail() {
  echo "::error::$1" >&2
  exit 1
}

contained_in() {
  git merge-base --is-ancestor "${sha}" "refs/remotes/origin/$1" 2>/dev/null
}

if [[ "${ref}" == "refs/heads/develop" ]]; then
  version="next-${sha:0:7}"
  tags=(next)
elif [[ "${ref}" == "${prefix}"* ]]; then
  version="${ref#"${prefix}"}"
  tags=("${version}")
  if [[ "${version}" =~ ${stable} ]]; then
    contained_in main || fail "Stable release ${version} must be tagged on a commit of main."
    highest="$(git tag --list "${component}-v*" | sed "s/^${component}-v//" | grep -E "${stable}" | sort -V | tail -n 1)"
    if [[ "${version}" == "${highest}" ]]; then
      tags+=(latest)
    fi
  elif [[ "${version}" =~ ${candidate} ]]; then
    contained_in develop || contained_in main ||
      fail "Release candidate ${version} must be tagged on a commit of develop or main."
  else
    fail "Invalid version '${version}'. Use X.Y.Z or X.Y.Z-rc.N."
  fi
else
  fail "Nothing to publish for ${ref}."
fi

echo "Version: ${version} | image tags: ${tags[*]}"
if [[ -n "${GITHUB_STEP_SUMMARY:-}" ]]; then
  echo "**${component}** version \`${version}\`, image tags: \`${tags[*]}\`" >> "${GITHUB_STEP_SUMMARY}"
fi
{
  echo "version=${version}"
  echo "tags<<TAGS_END"
  printf 'type=raw,value=%s\n' "${tags[@]}"
  echo "TAGS_END"
} >> "${GITHUB_OUTPUT:-/dev/stdout}"
