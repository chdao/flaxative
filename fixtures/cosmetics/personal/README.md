# Personal name banner cross-seam fixtures

Files read by tests on both sides of a seam, so that one side cannot change its half alone. All of them
are vendored byte for byte by charles/fluxer-native under `fixtures/cosmetics/personal/` (its `SOURCE`
file names the fork commit and each file's SHA-256), and every JSON file is parsed with its schema by
`packages/schema/src/domains/cosmetics/CosmeticsSchemas.test.ts` (`fixtures_parse_with_the_schemas`).
The ids are made up; `storage_key.txt` and `member_with_personal.json` name the same banner.

- `member_with_personal.json`: a `GuildMemberResponse` wearing an animated personal banner
  (`cosmetics.nameplate.personal: true`). Read by the API vitest
  `fluxer_api/src/api/cosmetics/tests/PersonalNameplateResolve.test.ts` (`member_with_personal_matches_fixture`:
  the member the API maps), by the gateway eunit `fluxer_gateway/test/personal_nameplates_features_tests.erl`
  (`member_cosmetics_personal_key_passes_through`), and by the client's `crates/fluxer-proto/tests/personal_nameplates.rs`
  (`member_with_personal_parses`).
- `guild_with_nameplate_flags.json`: a `GuildResponse` with `nameplate_flags` 19: bit 0
  (`HIDE_PERSONAL_NAMEPLATES`), bit 1 (reserved for #1494) and an unknown bit 4, which every side must keep.
  Read by the gateway eunit `personal_nameplates_features_tests.erl` (`nameplate_flags_round_trips_through_the_gateway`),
  by the API vitest `PersonalNameplateResolve.test.ts` (`guild_response_carries_nameplate_flags`), and by the
  client (`guild_nameplate_flags_parse_leniently`).
- `my_nameplates.json`: a `PersonalNameplateListResponse` (`GET /users/@me/nameplates`). Read by the API vitest
  `fluxer_api/src/api/cosmetics/tests/PersonalFixtures.test.ts` (`my_nameplates_matches_the_list_route`: the
  route's answer has the fixture's keys and types) and by the client
  (`personal_lists_parse_and_skip_bad_entries`).
- `my_guild_cosmetics.json`: a `MyGuildCosmeticsResponse` (`GET /guilds/{g}/members/@me/cosmetics`). Read by the
  API vitest `fluxer_api/src/api/cosmetics/tests/PersonalWearing.test.ts` and by the client (`my_guild_cosmetics_parses`).
- `everywhere_answer.json`: a `CosmeticsEverywhereResponse` with `hidden_count` (`PUT /users/@me/cosmetics/everywhere`).
  Read by the API vitest `PersonalWearing.test.ts` and by the client (`everywhere_hidden_count`).
- `storage_key.txt`: the storage key of a personal banner's picture, `nameplates/<banner id>/<8 hex digest>`: the
  same shape as a community banner's. Read by the media proxy's `fluxer_media_proxy/src/server/asset_path.rs` tests
  (`personal_banner_key_parses_as_nameplate`: the key it reads for `/nameplates/<id>/<hash>.webp`) and by the API
  vitest `fluxer_api/src/api/cosmetics/tests/PersonalFixtures.test.ts` (`storage_key_matches_the_key_the_api_writes`:
  `personalStorageKey` and the key a real upload stores).
