#!/usr/bin/env bash
# Link the runner's reference data and the existing Horizon bundle into this checkout.
set -euo pipefail
shared="${RUNNER_WORKSPACE:?}/shared-local"
source="${HORIZON_SHARED_SOURCE:-$HOME/code/horizon-parity/shared-local}"
version=$(sed -n 's/.*"version": *"\([^"]*\)".*/\1/p' research-lock.json | head -1)

if [ ! -f "$shared/minecraft/$version/prepared.json" ] && [ ! -f "$source/minecraft/$version/prepared.json" ]; then
  echo "::error::no imported Minecraft $version reference files in $source or $shared"
  exit 1
fi

mkdir -p "$shared" .local
for entry in "$source"/*; do
  [ -e "$entry" ] || continue
  name=$(basename "$entry")
  case "$name" in horizon-client|prepared|sounds|languages|*.log) continue ;; esac
  [ -e "$shared/$name" ] && continue
  if [ "$(uname)" = Darwin ]; then cp -cR "$entry" "$shared/"; else cp -R --reflink=auto "$entry" "$shared/"; fi
done

for entry in "$shared"/*; do
  name=$(basename "$entry")
  case "$name" in horizon-client|prepared|sounds|languages|*.log) continue ;; esac
  if [ -L ".local/$name" ] || [ ! -e ".local/$name" ]; then ln -sfn "$entry" ".local/$name"; fi
done

target=".local/horizon-client/$version"
bundle="$PWD/resources"
if [ ! -f "$bundle/horizon-resources.json" ] && [ -f "$target/horizon-resources.json" ]; then
  exit 0
fi
if [ ! -f "$bundle/horizon-resources.json" ]; then
  bundle="$source/horizon-client/$version"
fi
if [ ! -f "$bundle/horizon-resources.json" ]; then
  bundle="$shared/horizon-client/$version"
fi
if [ ! -f "$bundle/horizon-resources.json" ]; then
  echo "::error::no existing Horizon resource bundle for Minecraft $version"
  exit 1
fi

# Some harnesses use the legacy resource path.
if [ -L .local/horizon-client ]; then
  unlink .local/horizon-client
fi
mkdir -p .local/horizon-client
if [ -L "$target" ] || [ ! -e "$target" ]; then
  ln -sfn "$bundle" "$target"
elif [ ! -f "$target/horizon-resources.json" ]; then
  echo "::error::$target exists but is missing horizon-resources.json"
  exit 1
fi
