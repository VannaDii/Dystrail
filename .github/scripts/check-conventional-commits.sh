#!/bin/sh
# Fails when a line on standard input is not a Conventional Commits subject.
set -eu

pattern='^(build|chore|ci|docs|feat|fix|perf|refactor|revert|style|test)(\([a-z0-9._/-]+\))?!?: .+'
status=0

while IFS= read -r subject || [ -n "$subject" ]; do
  if ! printf '%s\n' "$subject" | grep -Eq "$pattern"; then
    echo "Not a conventional message: $subject"
    status=1
  fi
done

if [ "$status" -eq 0 ]; then
  echo "All messages are conventional."
else
  echo "Use type(scope): summary, for example: fix(game): stop the wagon at rivers"
fi
exit "$status"
