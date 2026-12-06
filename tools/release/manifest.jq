# The update manifest (schema 1) of one release, from the asset fragments `cargo xtask package`
# writes next to each package (auto-update spec §3.2). Run as
#
#   jq -n -f tools/release/manifest.jq \
#     --argjson linux "$LINUX_ASSET" --argjson windows "$WINDOWS_ASSET" \
#     --arg version 2026.1113.412 --arg channel nightly --arg commit "$GITHUB_SHA" \
#     --arg branch textchat --arg server https://git.forked.io --arg repo charles/fluxer-native \
#     --arg now 2026-11-13T18:02:11Z
#
# Every asset URL points at the immutable release native-<version>, never at the rolling
# `nightly` release. The Flaxative Preview (.forgejo/workflows/preview.yaml, multi-instance spec
# §13) passes `--arg release_prefix preview-`, and its URLs point at preview-<version>; nothing
# else is accepted as a prefix, and without it the prefix is `native-`. A fragment's `velopack` object is copied through (the client ignores it;
# feed-swap.sh checks Velopack's feed file against it). Nothing here names a package file: the
# names come from the fragments. Fails (jq exit 5) on a bad version, channel or fragment.
#
# The release workflow also passes `--slurpfile changelog changelog.json`, the `changelog` array
# tools/release/changelog.jq wrote; it becomes the manifest's `changelog` (the client shows it as
# "What's new"; one it cannot read is ignored, never an error). Without it there is none.

# The order of release versions YYYY.MMDD.N, the same as the client's `ReleaseVersion`
# (auto-update spec §3.5). feed-swap.sh reads this line too; keep it on one line.
def version_key: split(".") | map(tonumber);

def fail($what): error("manifest.jq: " + $what);

def plain_name:
  type == "string" and test("^[A-Za-z0-9_+-][A-Za-z0-9._+-]{0,127}$") and (contains("..") | not);

def check_fragment($which):
  if type != "object" then fail($which + " fragment is not an object")
  elif (.platform | type == "string" and test("^[a-z0-9_-]+$")) | not then fail($which + " fragment has no platform")
  elif (.kind | type == "string" and test("^[a-z0-9_-]+$")) | not then fail($which + " fragment has no kind")
  elif (.name | plain_name) | not then fail($which + " fragment's name is not a plain file name")
  elif (.sha256 | type == "string" and test("^[0-9a-fA-F]{64}$")) | not then fail($which + " fragment has no SHA-256")
  elif (.size | type == "number" and . >= 1 and . == floor) | not then fail($which + " fragment has no size")
  else . end;

def asset($base):
  {name, url: ($base + .name), sha256: (.sha256 | ascii_downcase), size, kind}
  + (if has("velopack") then {velopack} else {} end);

($server | sub("/+$"; "")) as $server
| ($repo | sub("^/+"; "") | sub("/+$"; "")) as $repo
| ($ARGS.named.release_prefix // "native-") as $prefix
| if ($prefix | IN("native-", "preview-")) | not then fail("release_prefix must be native- or preview-, got " + ($prefix | tostring))
  elif ($version | test("^[0-9]{4}\\.[0-9]{4}\\.[0-9]+$")) | not then fail("version must be YYYY.MMDD.N, got " + $version)
  elif ($channel | IN("nightly", "stable")) | not then fail("channel must be nightly or stable, got " + $channel)
  elif ($commit | test("^[0-9a-fA-F]{7,40}$")) | not then fail("commit must be 7-40 hex digits")
  elif ($server | test("^https?://[^/]+$")) | not then fail("server must be a scheme and a host, got " + $server)
  else . end
| ($linux | check_fragment("linux")) as $linux
| ($windows | check_fragment("windows")) as $windows
| if $linux.platform == $windows.platform then fail("both fragments are for " + $linux.platform) else . end
| ($server + "/" + $repo + "/releases/download/" + $prefix + $version + "/") as $base
| {
    schema: 1,
    channel: $channel,
    version: $version,
    commit: ($commit | ascii_downcase),
    branch: (if $branch == "" then null else $branch end),
    published_at: $now,
    notes_url: ($server + "/" + $repo + "/releases/tag/" + $prefix + $version),
    minimum_version: null,
    assets: {
      ($linux.platform): ($linux | asset($base)),
      ($windows.platform): ($windows | asset($base))
    }
  }
  + (($ARGS.named.changelog // [])
     | if length == 0 then {}
       elif length == 1 and (.[0] | type == "array") then {changelog: .[0]}
       else fail("changelog must be one JSON array") end)
