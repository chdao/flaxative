# Synced preferences fixture

`synced_preferences.b64` is a `user_settings.synced_preferences` value: a base64
`fluxer.user.preferences.v1.SyncedPreferences` message
(`packages/schema/proto/fluxer/user/preferences/v1/{preferences,pickers,accessibility}.proto`
in the fork at ba98441b4).

## How it was made

With the fork's own encoder, run read-only: the fork's generated schema
(`packages/schema/src/gen/fluxer/user/preferences/v1/*_pb.ts`) and its installed
`@bufbuild/protobuf` 2.16.0 (`packages/schema/node_modules`), the same `toBinary` + standard
padded base64 the server uses (`packages/schema/src/domains/user/SyncedPreferencesCodec.ts`,
`encodeSyncedPreferences`). Nothing was written inside the fork:

1. Copy the three `*_pb.ts` files into an empty directory outside the fork, under `gen/`, and
   give their relative imports a `.ts` extension
   (`sed -E 's#from "\./([a-z_]+)"#from "./\1.ts"#'`).
2. Symlink `node_modules` there to the fork's `packages/schema/node_modules` and add a
   `package.json` with `{"type":"module"}`.
3. Save the script below as `gen.mts` and run
   `node --experimental-transform-types gen.mts > synced_preferences.b64` (Node 22).

The snapshot sets every top-level field of `preferences.proto` at least once (1–3, 20–26,
40–45, 60–63, 80–82, 100–118), with maps of several entries, `int64`
(`last_used_ms`), a `double`, a `fixed64` and packed repeated fields. It also carries two
fields the schema does not know, set through protobuf-es's `$unknown` the way a newer client's
fields would survive in an older one: top-level field 999 (varint 42) and field 9 (varint 5)
inside `emoji_picker`. The native codec must keep both.

`favorite_gifs` URLs use `media.example.invalid` for the proxy; no real signed URL is in the
fixture.

```ts
// Encodes a SyncedPreferences snapshot with the fork's own generated schema and protobuf-es,
// exactly as packages/schema/src/domains/user/SyncedPreferencesCodec.ts does
// (toBinary + standard base64 with padding). Every top-level field of preferences.proto is set.
import {create, toBinary, fromBinary} from '@bufbuild/protobuf';
import {WireType} from '@bufbuild/protobuf/wire';
import {SyncedPreferencesSchema} from './gen/preferences_pb.ts';

const prefs = create(SyncedPreferencesSchema, {
	accessibility: {saturationFactor: 0.8, alwaysUnderlineLinks: true, fontSize: 16, autoSendKlipyGifs: true},
	accessibilityOverrides: {gifAutoplayDirty: true},
	textualPreview: {wrapText: true},
	emojiPicker: {
		usage: {
			'thumbsup': {count: 12, lastUsedMs: 1762900000000n},
			'1234567890123456789': {count: 3, lastUsedMs: 1762950000000n},
			'red_heart': {count: 7, lastUsedMs: 1762800000000n},
		},
		favoriteEmojiIds: ['1234567890123456789', 'fire'],
		collapsedCategoryIds: ['nature'],
	},
	stickerPicker: {
		usage: {'1300000000000000001': {count: 2, lastUsedMs: 1762700000000n}},
		favoriteStickerIds: ['1300000000000000001'],
		collapsedCategoryIds: [],
	},
	memesPicker: {
		usage: {'1300000000000000002': {count: 1, lastUsedMs: 1762600000000n}},
		favoriteMemeIds: ['1300000000000000002'],
		collapsedCategoryIds: ['recent'],
	},
	emoji: {skinTone: '\u{1F3FD}'},
	emojiStickerLayout: {emojiLayout: 2, stickerViewMode: 1},
	favoriteGifs: {
		entries: [
			{
				url: 'https://klipy.com/gifs/cat-wave',
				proxyUrl: 'https://media.example.invalid/external/abc/cat.mp4',
				width: 498,
				height: 280,
				media: {
					mp4: {src: 'https://static.klipy.com/cat.mp4', proxySrc: 'https://media.example.invalid/external/abc/cat.mp4', width: 498, height: 280},
					webp: {src: 'https://static.klipy.com/cat.webp', proxySrc: 'https://media.example.invalid/external/def/cat.webp', width: 249, height: 140},
				},
				contentType: 'video/mp4',
				placeholder: 'mAgKBQB3eHiAeIeAeHiAeHiAeA==',
			},
		],
		saveAsSavedMedia: true,
		seenFirstTimePrompt: true,
	},
	soundboardPicker: {favoriteSoundKeys: ['default:1', '1300000000000000003']},
	favorites: {
		channels: [{channelId: '1100000000000000001', guildId: '1000000000000000001', position: 1}],
		categories: [{id: 'cat-1', name: 'Mine', position: 0}],
		collapsedCategoryIds: ['cat-1'],
		hideMutedChannels: true,
	},
	recentMentions: {includeEveryone: false, includeRoles: true},
	sidebar: {inlineDmsCollapsed: true},
	memberList: {membersOpen: true},
	unreadChannels: {collapsedChannelIds: ['1100000000000000002']},
	mentionFrecency: {scopes: [{guildId: '1000000000000000001', entries: [{userId: '1200000000000000001', count: 4, lastAtMs: 1762000000000n}]}]},
	nagbars: {desktopDownload: true, invitesDisabled: {'1000000000000000001': true}},
	dismissedUpsells: {pickerPremium: true},
	guildNsfwAgreements: {agreedChannelIds: ['1100000000000000003']},
	whatsNew: {lastDismissedEntryId: '2026-10'},
	privacy: {disableStreamPreviews: true, showActiveNow: false},
	localSpamOverrides: {notSpammerUserIds: ['1200000000000000002']},
	sanitizeUrls: true,
	sound: {allSoundsDisabled: false, masterVolume: 0.75, disabledSounds: {message: true}, soundOverrides: {mute: 0.5}},
	spellcheck: {enabled: true, languages: ['en-US', 'fr-CA']},
	searchEngines: {textSearchEngineId: 'duckduckgo'},
	permissionLayout: {layout: 1, grid: 2},
	guildMemberLayout: {mode: 1},
	guildFolders: {expandedFolderIds: [42n]},
	hiddenGuildButtons: {downloadButton: true},
	keyboardModeIntro: {seen: true},
	inputMonitoring: {seenCta: true},
	voicePrompts: {skipP2pJoinConfirm: true},
	sudoPrompt: {lastUsedMfaMethod: 1},
	keybinds: {
		customKeybinds: [{id: 'ptt', action: 'push_to_talk', combo: {key: 'v', code: 'KeyV', ctrl: true}, enabled: true}],
		transmitMode: 'voice_activity',
		pushToTalkReleaseDelayMs: 20,
	},
	chatInput: {convertEmoticons: true},
	saveCameraUploadsToDevice: false,
	doubleTapReaction: {id: '1234567890123456789', name: 'blobwave'},
	channelFrecency: {usage: {'1100000000000000001': {totalUses: 9, recentUsesMs: [1762900000000n, 1762910000000n]}}},
	announcementPrompts: {hidePublishNudge: true},
	doubleTapAction: 1,
	swipeRightToLeftAction: 2,
});

// Field numbers a newer client could add (create() ignores $unknown, so set them after):
// they must survive a native round trip untouched.
prefs.$unknown = [{no: 999, wireType: WireType.Varint, data: new Uint8Array([0x2a])}];
prefs.emojiPicker!.$unknown = [{no: 9, wireType: WireType.Varint, data: new Uint8Array([0x05])}];

const bytes = toBinary(SyncedPreferencesSchema, prefs);
// Sanity: the fork decodes its own output.
fromBinary(SyncedPreferencesSchema, bytes);
process.stdout.write(Buffer.from(bytes).toString('base64'));
```

# Accessibility and privacy fixture

`accessibility_full.b64` is a `SyncedPreferences` snapshot whose `accessibility` block (1)
sets every member this client owns to a value other than the original's default, plus three
members it does not own (`enable_text_selection` 3, `custom_theme_css` 45, `zoom_level` 47)
and field 99, which `accessibility.proto` does not define, placed between members 13 and 44.
Its `privacy` block (80) sets all three members, with an undefined field 7 between 2 and 3.
Around them: `accessibility_overrides` (2), `emoji` (23), `sanitize_urls` (82) and an
undefined top-level field 999.

It was encoded by hand (a twenty-line Python encoder of varints, doubles and length-delimited
fields, in member order as listed above) and checked with
`protoc -I <upstream>/packages/schema/proto --decode=fluxer.user.preferences.v1.SyncedPreferences fluxer/user/preferences/v1/preferences.proto`
(upstream sync at 45cc79a94, read only), which reads every member back as intended and lists
the fields 99, 7 and 999 as unknown.

```python
import base64, struct, sys
def varint(v):
    out = bytearray()
    while v >= 0x80:
        out.append((v & 0x7f) | 0x80); v >>= 7
    out.append(v); return bytes(out)
def tag(n, wt): return varint((n << 3) | wt)
def vi(n, v): return tag(n, 0) + varint(v)
def dbl(n, v): return tag(n, 1) + struct.pack('<d', v)
def ln(n, b): return tag(n, 2) + varint(len(b)) + b
acc = b''.join([
    dbl(1, 0.5), vi(2, 1), vi(3, 1), vi(5, 0), vi(6, 1), dbl(10, 8.0), dbl(12, 18.0), vi(13, 1),
    vi(99, 7),
    vi(44, 1), ln(45, b'/* example theme */'), dbl(47, 1.25), vi(48, 2), vi(51, 1), vi(53, 0),
    vi(56, 1), vi(57, 1), dbl(60, 4.0), vi(62, 0), vi(63, 1), vi(68, 0),
])
priv = vi(1, 1) + vi(2, 0) + vi(7, 1) + vi(3, 1)
top = ln(1, acc) + ln(2, vi(1, 1)) + ln(23, ln(1, '\U0001F3FD'.encode())) + ln(80, priv) + vi(82, 1) + vi(999, 42)
if sys.argv[1:] == ['raw']:
    sys.stdout.buffer.write(top)
else:
    print(base64.b64encode(top).decode())
```

`python3 gen.py raw | protoc ... --decode=...` shows it; `python3 gen.py` prints the fixture.

# Spellcheck fixtures

`spellcheck_{full,engine_only,unknown_members}.bin` are raw `SyncedPreferences` bytes (not
base64) around the `spellcheck` block (101, `SpellcheckSettings`, `preferences.proto:61-67`
in the fork at 92fbde20e):

- `spellcheck_full`: every member of the block (`enabled` and `auto_detect` false, two
  `languages`, two `personal_dictionary` words, `engine = "system"`), between `emoji` (23),
  `sanitize_urls` (82), `search_engines` (102) and an undefined top-level field 999.
- `spellcheck_engine_only`: a block holding only `engine = "system"`, between 82 and 102.
- `spellcheck_unknown_members`: every member plus two the schema does not define, 9 (varint)
  between `languages` and `personal_dictionary` and 17 (a string) after it; top-level 999.

They were encoded by hand with the Python below (`python3 gen.py fixtures/prefs`) and checked
with `protoc -I <fork>/packages/schema/proto --decode=fluxer.user.preferences.v1.SyncedPreferences fluxer/user/preferences/v1/preferences.proto < <file>`
(read only), which reads every member back as intended and lists 9, 17 and 999 as unknown.

```python
import sys
def varint(v):
    out = bytearray()
    while v >= 0x80:
        out.append((v & 0x7f) | 0x80); v >>= 7
    out.append(v); return bytes(out)
def tag(n, wt): return varint((n << 3) | wt)
def vi(n, v): return tag(n, 0) + varint(v)
def ln(n, b):
    if isinstance(b, str): b = b.encode()
    return tag(n, 2) + varint(len(b)) + b
full_block = b''.join([
    vi(1, 0), ln(2, 'en-US'), ln(2, 'fr-CA'), ln(3, 'Flaxative'), ln(3, 'Hampus'),
    vi(4, 0), ln(5, 'system'),
])
fixtures = {
    'spellcheck_full': ln(23, ln(1, '\U0001F3FD')) + vi(82, 1) + ln(101, full_block)
        + ln(102, ln(1, 'duckduckgo')) + vi(999, 42),
    'spellcheck_engine_only': vi(82, 1) + ln(101, ln(5, 'system')) + ln(102, ln(1, 'duckduckgo')),
    'spellcheck_unknown_members': ln(101, b''.join([
        vi(1, 1), ln(2, 'de'), vi(9, 7), ln(3, 'Fluxer'), ln(17, 'future'), vi(4, 1), ln(5, 'auto'),
    ])) + vi(999, 42),
}
out_dir = sys.argv[1]
for name, raw in fixtures.items():
    with open(f'{out_dir}/{name}.bin', 'wb') as f:
        f.write(raw)
```
