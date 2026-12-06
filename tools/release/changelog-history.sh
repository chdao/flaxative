#!/usr/bin/env bash
# Says which earlier releases already had the lines of this build's `## Unreleased`
# (CHANGELOG.md's header, tools/release/changelog.jq), as the JSON array changelog.jq takes as
# `history`: [{version, keys}], one entry per release tag native-<version> whose CHANGELOG.md has
# at least one of those lines, `keys` the ones it has.
#
#   tools/release/changelog-history.sh <YYYY.MMDD.N> <CHANGELOG.md> > history.json
#
# Reads the CHANGELOG.md of every tag native-<version> older than <version>, newest first, at
# most CHANGELOG_HISTORY_MAX_TAGS (300) of them. A tag without CHANGELOG.md, or without any of
# the lines, is skipped, not an end: tags of other branches (main, textchat, parity: all publish
# native-*) sit between them. Any tag that has a line is a release that shipped it, whichever
# branch it came from. Tags never move: the same commit always gets the same answer.
#
# The tags are listed with `git ls-remote` and each file is read through the Forgejo API
# (`/raw/CHANGELOG.md?ref=<tag>`) of GITHUB_SERVER_URL / GITHUB_REPOSITORY, with the token in
# GITHUB_TOKEN, which only ever goes into a header file or git's environment, never onto a
# command line or into the log. Everything passes between the tools in files.
#
# Never fails the release: exit 0 with the whole history; exit 3, with a warning on stderr and
# whatever history it has (valid JSON, possibly []), when anything went wrong (tags not listed,
# a file not read, a tool failing). Lines it could not date count as this build's in this
# build's manifest only; the release workflow then leaves "What's new" out of the release body.
#
# Dry run (the tests): CHANGELOG_HISTORY_DRY_RUN=<dir>, where <dir>/<tag>/CHANGELOG.md is the
# file of tag <tag> (a tag directory without one: no CHANGELOG.md);
# CHANGELOG_HISTORY_DRY_RUN_FAIL=<tag> makes reading that tag's file fail.
#
# Needs bash, coreutils, jq, git and curl (curl and git only outside the dry run).
set -uo pipefail

warn() { echo "changelog-history: warning: $*" >&2; }

if [ $# -ne 2 ]; then
  warn "usage: changelog-history.sh <YYYY.MMDD.N> <CHANGELOG.md>"
  echo "[]"
  exit 3
fi
version=$1
file=$2
here=$(cd "$(dirname "$0")" && pwd)
max_tags=${CHANGELOG_HISTORY_MAX_TAGS:-300}

tmp=$(mktemp -d) || { warn "no temporary directory"; echo "[]"; exit 3; }
trap 'rm -rf "$tmp"' EXIT
: >"$tmp/history.ndjson"

# The walk, in a subshell that stops at the first failing command; its exit status says whether
# the history is complete (0), or not (anything else).
walk() (
  set -euo pipefail
  jq_cl() { jq -n -f "$here/changelog.jq" "$@"; }
  printf '%s' "$version" | grep -Eqx '[0-9]{4}\.[0-9]{4}\.[0-9]+'
  printf '%s' "$max_tags" | grep -Eqx '[0-9]{1,5}'
  [ -f "$file" ]

  if [ -n "${CHANGELOG_HISTORY_DRY_RUN:-}" ]; then
    list_tags() { (cd "$CHANGELOG_HISTORY_DRY_RUN" && for d in native-*; do [ -d "$d" ] && echo "$d"; done) || true; }
    # 0: read, 1: no CHANGELOG.md, 2: an error.
    read_file() {
      [ "${CHANGELOG_HISTORY_DRY_RUN_FAIL:-}" = "$1" ] && return 2
      [ -f "$CHANGELOG_HISTORY_DRY_RUN/$1/CHANGELOG.md" ] || return 1
      cp "$CHANGELOG_HISTORY_DRY_RUN/$1/CHANGELOG.md" "$2"
    }
  else
    : "${GITHUB_SERVER_URL:?}" "${GITHUB_REPOSITORY:?}" "${GITHUB_TOKEN:?}"
    server=${GITHUB_SERVER_URL%/}
    api="$server/api/v1/repos/$GITHUB_REPOSITORY"
    auth="$tmp/auth"
    (umask 077 && printf 'Authorization: token %s\n' "$GITHUB_TOKEN" >"$auth")
    list_tags() {
      GIT_TERMINAL_PROMPT=0 GIT_CONFIG_COUNT=1 GIT_CONFIG_KEY_0=http.extraHeader \
        GIT_CONFIG_VALUE_0="Authorization: token $GITHUB_TOKEN" \
        git ls-remote --tags --refs "$server/$GITHUB_REPOSITORY.git" 'refs/tags/native-*' |
        awk '{ sub("^refs/tags/", "", $2); print $2 }'
    }
    read_file() {
      local code
      code=$(curl -sS --retry 3 --retry-all-errors -o "$2" -w '%{http_code}' -H "@$auth" \
        "$api/raw/CHANGELOG.md?ref=$1") || return 2
      case "$code" in
        200) return 0 ;;
        404) return 1 ;;
        *) return 2 ;;
      esac
    }
  fi

  jq_cl --rawfile md "$file" --arg mode open >"$tmp/open.json"
  [ "$(jq 'length' "$tmp/open.json")" -gt 0 ] || exit 0
  list_tags >"$tmp/tags.txt"
  # Release tags older than this version, newest first, at most max_tags.
  { grep -E '^native-[0-9]{4}\.[0-9]{4}\.[0-9]+$' "$tmp/tags.txt" || true; } |
    jq -R -s -r --arg v "$version" --argjson max "$max_tags" '
      def key: split(".") | map(tonumber);
      split("\n") | map(select(. != "") | ltrimstr("native-"))
      | map(select(key < ($v | key))) | sort_by(key) | reverse | .[:$max] | .[] | "native-" + .' \
      >"$tmp/older.txt"

  complete=0
  while IFS= read -r tag; do
    status=0
    read_file "$tag" "$tmp/tag.md" || status=$?
    if [ "$status" = 1 ]; then
      continue
    elif [ "$status" != 0 ]; then
      warn "cannot read CHANGELOG.md of $tag; skipped"
      complete=1
      continue
    fi
    jq_cl --rawfile md "$tmp/tag.md" --arg mode present --slurpfile open "$tmp/open.json" \
      >"$tmp/present.json"
    jq -c --arg v "${tag#native-}" 'select(length > 0) | {version: $v, keys: .}' \
      "$tmp/present.json" >>"$tmp/history.ndjson"
  done <"$tmp/older.txt"
  exit "$complete"
)

walk
status=$?
if ! jq -s -c '.' "$tmp/history.ndjson" 2>/dev/null; then
  echo "[]"
  status=1
fi
if [ "$status" != 0 ]; then
  warn "the history is incomplete; lines it could not date count as $version's in this build"
  exit 3
fi
exit 0
