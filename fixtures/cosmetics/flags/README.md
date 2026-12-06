# Flag banner cross-seam fixtures

Files read by tests on both sides of a seam (charles/fluxer-native#1528), so that one side cannot change its half
alone. A flag banner is not a picture: the server stores and sends only a code, and the client draws the flag. The
client vendors these files byte for byte (as it does `../personal_nameplates/`), and every JSON file is parsed with
its schema by `packages/schema/src/domains/cosmetics/FlagBannerSchemas.test.ts` (`fixtures_parse_with_the_schemas`).
The ids are made up.

- `member_with_flag.json`: a `GuildMemberResponse` wearing an instance banner and the flag `CA`. `cosmetics.nameplate`
  is exactly what it would be without the flag. Read by the API vitest
  `fluxer_api/src/api/cosmetics/tests/FlagBanners.test.ts` (`wear_request_and_response_match_fixtures`) and the
  gateway eunit `fluxer_gateway/test/flag_banners_features_tests.erl` (`member_cosmetics_flag_key_passes_through`).
- `member_with_subdivision_flag.json`: a `GuildMemberResponse` wearing only the subdivision flag `CA-QC` (no banner,
  no font: `cosmetics` is still sent). Read by the API vitest (`subdivision_codes_are_accepted_and_sent_as_stored`)
  and the same gateway test.
- `guild_with_nameplate_flags_4.json`, `guild_with_nameplate_flags_5.json`: a `GuildResponse` with `nameplate_flags` 4
  (bit 2 `HIDE_FLAGS`) and 5 (bits 0 and 2). Read by the gateway eunit (`nameplate_flags_4_and_5_round_trip`).
- `patch_hide_flags_request.json`, `patch_both_request.json`, `patch_legacy_request.json`: `PATCH /guilds/{g}` bodies.
  The first hides flag banners and leaves bit 0 alone (`nameplate_flags` 4, `nameplate_flags_mask` 4), the second
  sets both bits (5 and 5), the third is what a client that knows only bit 0 sends (`nameplate_flags` 0, no mask: bit
  2 is kept). Read by the API vitest (`patch_requests_match_fixtures`) and the schema test.
- `wear_request.json`, `wear_response.json`: the body and the answer of `PUT /guilds/{g}/members/@me/cosmetics`
  choosing an instance banner and the flag `CA`. Read by the API vitest (`wear_request_and_response_match_fixtures`).
- `my_guild_cosmetics.json`: a `MyGuildCosmeticsResponse` with `flag` and `flag_displayed`. Read by the API vitest
  (`my_guild_cosmetics_answers_the_flag_and_whether_it_is_displayed`).
- `discovery_features.json`: the cosmetics part of `/.well-known/fluxer`'s `features`, with `flag_banners`. Read by the
  API vitest `FlagBanners.test.ts` (`discovery_and_session_data_advertise_flag_banners`).
- `ready_gateway_features.json`: READY's `gateway_features` from a new gateway behind a new API. Read by the gateway
  eunit (`ready_matches_fixture`).
