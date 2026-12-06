#!/usr/bin/env bash
# fj.sh — call the Forgejo API at git.forked.io with the token from ~/.git-credentials.
#
#   tools/fj.sh <METHOD> <api-path> [json-body]
#
#   tools/fj.sh GET  '/repos/charles/fluxer-native/issues?labels=task&state=open&limit=50'
#   tools/fj.sh POST '/repos/charles/fluxer-native/issues' '{"title":"Task 2: ...","body":"..."}'
#
# The token is read into a shell variable and handed to curl through a config file on stdin
# (`-K -`), so it never appears on a command line, in `ps`, or in any output. No `set -x`.
set -euo pipefail

if [ "$#" -lt 2 ] || [ "$#" -gt 3 ]; then
  echo "usage: fj.sh <METHOD> <api-path> [json-body]" >&2
  exit 64
fi

method=$1
path=$2
body=${3-}
host=git.forked.io
credentials=${FJ_CREDENTIALS_FILE:-$HOME/.git-credentials}

if [ ! -r "$credentials" ]; then
  echo "fj.sh: cannot read $credentials" >&2
  exit 1
fi

# Line format: https://<user>:<token>@git.forked.io
token=$(sed -n "s#^https://[^:/]*:\([^@]*\)@${host}\$#\1#p" "$credentials" | head -n 1)
if [ -z "$token" ]; then
  echo "fj.sh: no token for $host in $credentials" >&2
  exit 1
fi

args=(-sS --fail-with-body -X "$method" -H 'Accept: application/json' -K -)
if [ -n "$body" ]; then
  args+=(-H 'Content-Type: application/json' --data-binary "$body")
fi

if printf 'header = "Authorization: token %s"\n' "$token" |
  curl "${args[@]}" "https://${host}/api/v1/${path#/}"; then
  echo
else
  rc=$?
  echo >&2
  exit "$rc"
fi
