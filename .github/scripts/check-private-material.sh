#!/bin/sh
# Fails when the repository tracks private review material or a path from a
# personal machine. Review notes, screen-review captures and release working
# files stay off the public repository.
set -eu

status=0

private_paths=$(git ls-files -- ':(icase)review' ':(icase)docs/ux' ':(icase)docs/release' ':(icase)RECOVERY.md' ':(icase)progress.md')
if [ -n "$private_paths" ]; then
  echo "Private material is tracked. Remove these paths:"
  echo "$private_paths"
  status=1
fi

home_paths=$(git grep -I -n -E '/(Users|home)/[A-Za-z0-9._-]+' -- . ':(exclude).github/scripts/check-private-material.sh' || true)
if [ -n "$home_paths" ]; then
  echo "A path from a personal machine is tracked. Replace it with a relative path:"
  echo "$home_paths"
  status=1
fi

if [ "$status" -eq 0 ]; then
  echo "No private material found."
fi
exit "$status"
