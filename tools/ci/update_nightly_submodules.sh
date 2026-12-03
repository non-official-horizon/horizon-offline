#!/usr/bin/env bash
set -euo pipefail

: "${SUBMODULE_COMMITS:?Missing submodule commits from the pick job}"
while read -r sha path; do
  git -C "$path" -c credential.helper= -c 'credential.helper=!gh auth git-credential' \
    fetch --no-tags --depth=1 origin "$sha"
  git -C "$path" checkout --detach "$sha"
done <<< "$SUBMODULE_COMMITS"
