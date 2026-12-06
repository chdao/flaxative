# The changelog of one release, from CHANGELOG.md (its header says how the file is written and
# how lines get their version). Three modes, chosen with `--arg mode`:
#
#   build (the default)
#     jq -n -f tools/release/changelog.jq --rawfile md CHANGELOG.md --arg version 2026.1202.590 \
#       --slurpfile history history.json
#     `history` is what tools/release/changelog-history.sh wrote: [{version, keys}], the keys
#     (`open` mode) of the unreleased lines earlier release tags (native-<version>) already
#     had, or an empty file. Writes
#     {"changelog": [...], "notes": "..."}:
#       changelog  the manifest's `changelog` (auto-update spec §3.2): the newest versions first,
#                  [{version, entries: [{kind: "highlight"|"fix"|"other", text, issue?}]}], only
#                  versions with lines, at most MAX_VERSIONS of them and MAX_BYTES bytes of
#                  compact UTF-8 JSON (the oldest versions go first).
#       notes      the "What's new" part of the release page: this version's lines as Markdown,
#                  or "" when it has none.
#   open
#     --rawfile md CHANGELOG.md: the keys of the lines under `## Unreleased`, a JSON array.
#   present
#     --rawfile md <an older CHANGELOG.md> --slurpfile open <open's output>: those of `open` the
#     file has (anywhere), a JSON array. Older files are read leniently: they never fail.
#
# A line's version is the earliest of: its own section's (`## Unreleased` is $version), the
# oldest history version whose file has the line, and $version (a line is never newer than the
# build that ships it). Build and open fail (jq exit 5) on a section heading that is neither
# `Unreleased` nor a release version, a non-blank line in a section that is neither a `- ` line
# nor a heading (a wrapped line, a `* ` bullet), a line longer than MAX_TEXT characters or a bad
# $version.

def MAX_VERSIONS: 60;
def MAX_BYTES: 96000;
def MAX_TEXT: 300;

# The order of release versions YYYY.MMDD.N, as in manifest.jq.
def version_key: split(".") | map(tonumber);
# A release version as the client's `ReleaseVersion` reads and writes it: four-digit year,
# a month-day, a run number without leading zeros.
def is_version:
  type == "string"
  and test("^[0-9]{4}\\.(0[1-9]|1[0-2])(0[1-9]|[12][0-9]|3[01])\\.(0|[1-9][0-9]{0,9})$");
def earliest($a; $b): if ($a | version_key) <= ($b | version_key) then $a else $b end;

def fail($what): error("changelog.jq: " + $what);

# What identifies a line across builds: its text and its issue number.
def key: .text + "\u0000" + ((.issue // "") | tostring);

# Plain text: control characters (C0, DEL, C1; a tab or line break) are spaces; invisible
# direction marks, isolates and overrides, the Arabic letter mark, zero-width spaces and joiners
# and the byte-order mark are gone; runs of spaces are one; trimmed.
def clean:
  explode
  | map(if . < 32 or (. >= 127 and . <= 159) then 32 else . end)
  | map(select(((. >= 8234 and . <= 8238) or (. >= 8294 and . <= 8297) or (. >= 8203 and . <= 8207)
      or . == 1564 or . == 65279) | not))
  | implode
  | gsub(" {2,}"; " ")
  | sub("^ "; "") | sub(" $"; "");

# CHANGELOG.md -> [{section: "unreleased"|<version>, kind, text, issue}], in file order. With
# $strict false (an older file), what would fail is skipped instead.
def parse($strict):
  def bad($what): if $strict then fail($what) else . end;
  reduce (split("\n")[] | sub("\r$"; "")) as $line (
    {section: null, kind: "other", out: []};
    if ($line | test("^## ")) then
      ($line | sub("^## +"; "") | sub(" +$"; "")) as $heading
      | if $heading == "Unreleased" then .section = "unreleased" | .kind = "other"
        elif ($heading | is_version) then .section = $heading | .kind = "other"
        else bad("unknown section heading: " + $line) | .section = null end
    elif ($line | test("^### ")) then
      .kind = ({"Highlights": "highlight", "Fixes": "fix"}[$line | sub("^### +"; "") | sub(" +$"; "")] // "other")
    elif .section == null then .
    elif ($line | test("^- ")) then
      ($line | capture("^- +(?<text>.*?)(?: *\\(#(?<issue>[1-9][0-9]{0,6})\\))? *$")) as $m
      | ($m.text | clean) as $text
      | if ($text | length) > MAX_TEXT then bad("line longer than \(MAX_TEXT) characters: " + $line)
        elif $text == "" then .
        else .out += [{section, kind, text: $text, issue: ($m.issue | if . then tonumber else null end)}] end
    elif ($line | test("^\\s*$")) then .
    else bad("not a `- ` line or a heading (a wrapped line or another bullet?): " + $line) end)
  | .out;

# The oldest history version that has each line: key -> version. Anything malformed in it is
# ignored.
def attributions($history):
  [ ($history | if type == "array" then .[] else empty end) | arrays | .[] | objects
    | select(.version | is_version) | .version as $version
    | .keys | arrays | .[] | strings | {key: ., version: $version} ]
  | reduce .[] as $seen ({};
      .[$seen.key] = (if .[$seen.key] == null then $seen.version else earliest(.[$seen.key]; $seen.version) end));

def bullet: "- " + .text + (if .issue then " (#\(.issue))" else "" end);

def build:
  $ARGS.named.version as $version
  | if ($version | is_version) | not then fail("version must be YYYY.MMDD.N, got " + ($version | tostring)) else . end
  | attributions($ARGS.named.history // []) as $known
  | [ $md | parse(true) | .[]
      | (if .section == "unreleased" then $version else .section end) as $own
      | . + {version: earliest(earliest($own; $known[key] // $own); $version)} ]
  # A line written twice counts once, where it comes first.
  | reduce .[] as $line ({seen: {}, out: []};
      if .seen[$line | key] then . else .seen[$line | key] = true | .out += [$line] end)
  | .out
  | group_by(.version)
  | map({version: .[0].version,
         entries: map({kind, text} + (if .issue then {issue} else {} end))})
  | sort_by(.version | version_key) | reverse
  | .[:MAX_VERSIONS]
  | until((tojson | utf8bytelength) <= MAX_BYTES; .[:-1])
  | . as $changelog
  | ([$changelog[] | select(.version == $version) | .entries[]]) as $mine
  | {
      changelog: $changelog,
      notes: (if ($mine | length) == 0 then "" else
        "## What's new\n\n"
        + ([("highlight", "fix", "other") as $kind | $mine[] | select(.kind == $kind) | bullet] | join("\n"))
        + "\n" end)
    };

($ARGS.named.mode // "build") as $mode
| if $mode == "build" then build
  elif $mode == "open" then [$md | parse(true) | .[] | select(.section == "unreleased") | key] | unique
  elif $mode == "present" then
    ($md | parse(false) | map(key)) as $has
    | [$ARGS.named.open | .[0] // [] | .[] | select(IN($has[]))]
  else fail("unknown mode " + $mode) end
