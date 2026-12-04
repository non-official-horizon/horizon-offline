#!/usr/bin/env bash
set -euo pipefail

: "${SUBMODULE_COMMITS:?Missing submodule commits from the pick job}"
git_auth=(-c credential.helper= -c 'credential.helper=!gh auth git-credential')
while read -r sha path; do
  git submodule sync -- "$path"
  git "${git_auth[@]}" submodule update --init -- "$path"
  git -C "$path" "${git_auth[@]}" fetch --no-tags --depth=1 origin "$sha"
  git -C "$path" checkout --detach "$sha"
  git -C "$path" submodule sync --recursive
  git -C "$path" "${git_auth[@]}" submodule update --init --recursive
done <<< "$SUBMODULE_COMMITS"
