# Name banner switches for other communities (charles/fluxer-native#1541)

Wire fixtures shared by the API tests (`fluxer_api/src/api/cosmetics/tests/CosmeticsBannerSwitches.test.ts`)
and the client.

- `nameplate_flags` bit 1 (2) `HIDE_EXTERNAL_NAMEPLATES`: banners of other communities are not shown in this one.
- `nameplate_flags` bit 4 (16) `NO_WEAR_ELSEWHERE`: this community's banners are not worn in other communities.
- Both are set with `PATCH /guilds/{g}` and `nameplate_flags_mask` naming only the bits sent. Advertised by
  discovery `features.nameplate_switches_external` and READY's `gateway_features` entry
  `nameplate_switches_external` (an opt-in the API sends in `enabled_gateway_features`; off with member
  cosmetics).

| File | Body |
|---|---|
| `patch_hide_external_request.json` | hide other communities' banners here |
| `patch_keep_inside_request.json` | keep this community's banners inside it |
| `patch_both_off_request.json` | both off (the defaults) in one request |
| `discovery_features.json` | the discovery entry (only reported) |
| `ready_gateway_features.json` | READY's list on a server with every cosmetics opt-in |
