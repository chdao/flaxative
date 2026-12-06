# Fluxer VOICE interop report (read-only investigation)

Repo: the Fluxer fork checkout (`~/src/fluxer-soundboard`). All paths below are relative to that root unless they start with `~/`. I modified nothing.

**Headline findings for the Rust client:**
- **Connection:** the room is a normal LiveKit SFU room. The token comes from VOICE_SERVER_UPDATE.
- **Identity:** the participant identity is `user_<uid>_<connId>`, and connId is a "tail-scale" word pair.
- **Subscriptions:** clients connect with `autoSubscribe:false`. They subscribe to microphone tracks explicitly and unsubscribe them while deafened.
- **E2EE:** this is LiveKit's shared-key E2EE. The key string comes from the `e2ee_key` field and goes through PBKDF2, so the Rust SDK can do it. The gateway refuses non-capable clients from an E2EE-active channel.
- **Soundboard and entrance sounds:** these are gateway events. Each client downloads the file and plays it locally; nothing is mixed into a published track.
- **Codec negotiation:** a voice-only client should send one op 1 SELECT_PROTOCOL message on topic `fluxer.rtc.codec-negotiation.v1`.

---

## 1. Voice join flow (gateway, REST, server)

**Opcodes** are in `packages/constants/src/GatewayConstants.ts:5-24`: VOICE_STATE_UPDATE=4, VOICE_SERVER_PING=5, GATEWAY_ERROR=12, VOICE_SIGNAL=13.

**Op 5 VOICE_SERVER_PING is unused.** It is only mapped in `fluxer_gateway/src/utils/constants.erl:40,61`. `gateway_handler_dispatch.erl:58-102` has no handler, and the app never sends it.

**Op 4 client payload.** The type is in `fluxer_app/src/features/gateway/transport/GatewaySocket.ts:102-112`:
```ts
export interface GatewayVoiceStateUpdateParams {
	guild_id: string | null; channel_id: string | null;
	self_mute: boolean; self_deaf: boolean; self_video: boolean; self_stream: boolean;
	viewer_stream_keys?: ReadonlyArray<string>; connection_id: string | null; p2p?: boolean;
}
```
- `buildVoiceStatePayload` (`:604-616`) adds `is_mobile`, plus `latitude` and `longitude` (strings, optional).
- The server reads these fields in `fluxer_gateway/src/session/session_voice_connect.erl:55-70`. Its defaults are false or null. `viewer_stream_keys` and `p2p` default to undefined.
- **Join:** `sendVoiceStateConnect` (`fluxer_app/src/features/voice/engine/VoiceChannelConnector.tsx:170-199`) sends `{guild_id, channel_id, self_mute, self_deaf, self_video:false, self_stream:false, viewer_stream_keys:[], connection_id: <current or null>}`. `connection_id` is null on a fresh join, and the server generates one. The app adds `p2p:true` only when the user consented to P2P; a native client should never send it.
- **Leave:** `sendVoiceStateDisconnect` (`:201-217`) sends `{guild_id, channel_id:null, self_mute:true, self_deaf:true, self_video:false, self_stream:false, viewer_stream_keys:[], connection_id}`.
- **Server leave semantics** (`session_voice_connect.erl:109-121`):
  - guild_id null, channel_id null and connection_id null disconnects all of the user's connections.
  - null/null with a connection_id disconnects that DM connection.
  - guild_id null with a channel_id is a DM call.
- **Mute/deaf/video/stream and other devices:** send op 4 again with the same guild, channel and connection_id. `fluxer_app/src/features/devtools/commands/VoiceStateCommands.tsx:204-233` does this to control the user's other devices by connection_id.
- **Move:** send op 4 with a new channel_id and the same connection_id.
- **Server rate limits:** VOICE_SIGNAL is limited to 240 per 10 s (`gateway_handler_rate_limit.erl:18-19`). Op 4 is queued in the gateway (`gateway_handler_voice.erl`).

**E2EE capability is advertised in IDENTIFY, not in op 4.** It is the `properties.e2ee_capable` field (`GatewaySocket.ts:90`, filled at `fluxer_app/src/features/platform/utils/ClientInfo.ts:306-340`). The server stores it at `session_init.erl:254`.

**VOICE_SERVER_UPDATE dispatch** (handler: `fluxer_app/src/features/voice/events/VoiceServerUpdate.ts:7-25`):
```ts
interface VoiceServerUpdateSfuPayload { p2p?: undefined; token: string; endpoint: string; connection_id: string; guild_id?: string; channel_id?: string; e2ee_key?: string | null; }
interface VoiceServerUpdateP2pPayload { p2p: true; ice_servers: Array<Pick<RTCIceServer,'urls'>>; connection_id: string; guild_id?: string; channel_id?: string; }
```
- Server builders: `fluxer_gateway/src/session/session_voice_dispatch.erl:177-205` (guild; adds `e2ee_key` when present), `guild/voice/dm_voice_token.erl:185-205` (DM), `call/call_voice.erl:414-433` (DM region change).
- When the payload has `p2p:true`, the client builds a mesh room instead of LiveKit (`engine/mesh/*`). A native client can ignore this as long as it never sends `p2p`.

**VOICE_STATE_UPDATE dispatch, VoiceState type** (`fluxer_app/src/features/gateway/types/GatewayVoiceTypes.ts:5-23`):
```ts
export interface VoiceState { guild_id: string; channel_id: string | null; user_id: string; connection_id: string; session_id?: string; is_mobile?: boolean; mute: boolean; deaf: boolean; self_mute: boolean; self_deaf: boolean; self_video: boolean; self_stream: boolean; viewer_stream_keys?: ReadonlyArray<string> | null; suppress?: boolean; member?: GuildMemberData; e2ee_capable?: boolean; p2p?: boolean; }
```
- The server's full default set is in `fluxer_gateway/src/guild/voice/voice_state_utils.erl:104-127`. It also includes `version` (int, starting at 0), `region_id` and `server_id`.
- Broadcasts strip `region_id`, `server_id`, `latitude` and `longitude` (`:129-142`).
- `viewer_stream_keys` defaults to `[]`. Stream key format: `<guildId>:<channelId>:<connectionId>`, `dm:<channelId>:<connId>`, or `stream:<connId>` (`fluxer_app/src/features/voice/components/StreamKeys.ts:11-20`).
- Permissions: `suppress` is true when the user cannot speak. `self_stream` and `self_video` are forced false without the permission (`voice_utils.erl:33-54`).

**Op 13 VOICE_SIGNAL is for P2P mesh only.**
- Send: `{guild_id, channel_id, to, data}`, at most 16000 bytes (`GatewaySocket.ts:114-121,622-631`).
- Receive: `{guild_id?, channel_id, from, user_id, data}` (`events/VoiceSignal.ts:9-15`).
- A native SFU client does not need it.

**Gateway error op 12** carries `{code, message}` (`GatewaySocket.ts:973-981`). Voice codes are listed at `GatewayConstants.ts:49-75`. There is also `VOICE_E2EE_REQUIRED` (`fluxer_gateway/src/gateway/gateway_errors.erl:161-182`).

**CALL_CREATE / CALL_UPDATE / CALL_DELETE** (DM calls):
- CREATE and UPDATE (`events/CallCreate.ts:9-15`, `CallUpdate.ts:8-14`): `{channel_id, message_id?, region?, ringing?: string[], voice_states?: CallVoiceState[]}`.
- `CallVoiceState` is `{user_id, channel_id?, session_id?, self_mute?, self_deaf?, self_video?, self_stream?}`.
- DELETE is `{channel_id}`.

**Voice REST endpoints** (`fluxer_app/src/features/app/constants/Endpoints.ts:98-102,255-261`; controllers `fluxer_api/src/api/channel/controllers/CallController.ts`, `ChannelController.ts:92`):

| Method and path | Body / response | Notes |
|---|---|---|
| GET `/channels/:id/call` | returns `{ringable, silent}` | |
| PATCH `/channels/:id/call` | `{region?: string\|null, latitude?, longitude?}` | |
| POST `/channels/:id/call/ring` | `{recipients?: snowflake[], latitude?, longitude?}` | 5 per 10 s per channel |
| POST `/channels/:id/call/stop-ringing` | same body as ring | |
| POST `/channels/:id/call/end` | | |
| GET `/channels/:id/rtc-regions` | returns `[{id, name, emoji}]` | `packages/schema/src/domains/channel/ChannelSchemas.ts:22-26` |
| POST `/voice/channels/:id/entrance-sound` | `{sound_id}` | 3 per 30 s |
| GET/POST `/users/@me/entrance-sounds[/:id]` | | |
| `/users/@me/entrance-sound-selections` | | |

**Token and room naming** (`fluxer_api/src/api/infrastructure/LiveKitService.ts`):
- The token TTL is 600 s (`:33`).
- Room name (`:344-349`): `guild_${guildId}_channel_${channelId}` or `dm_channel_${channelId}`.
- Identity (`:351-353`): `user_${userId}_${connectionId}`.
- Metadata JSON (`:121-134`): `user_id, channel_id, connection_id, region_id, server_id, token_nonce, issued_at`, plus `guild_id` or `dm_call:"true"`.
- Grants (`:141-147`): `canPublish: !deaf && sources>0`, `canSubscribe: !deaf`, and `canPublishSources` = MICROPHONE / CAMERA / SCREEN_SHARE + SCREEN_SHARE_AUDIO depending on permissions (`:37-50`).
- Server mute does two things. It sets participant attribute `server_mute: 'true'` (`:35,228-238`) and calls `mutePublishedTrack` on the user's tracks.
- `connectionId` comes from `generateConnectionId()`, which returns `${tail}-${scale}` (`fluxer_api/src/api/words/Words.ts:6-8`). It is assigned in `fluxer_api/src/api/voice/VoiceService.ts:134,217`.
- The gateway asks the API for tokens with the RPC `voice_get_token` (`fluxer_api/src/api/rpc/RpcService.ts:409-434`; request builder `fluxer_gateway/src/guild/voice/voice_utils.erl:57-75`).
- The pending connection is confirmed by the LiveKit `participant_joined` webhook (`fluxer_api/src/api/infrastructure/LiveKitWebhookService.ts:230-247`, `guild_voice_connection_confirm.erl`). The client therefore only has to actually join LiveKit.
- Client-side identity parsing (`fluxer_app/src/features/voice/utils/VoiceParticipantIdentity.ts:8-15`) uses regex `/^user_(\d+)_(.+)$/`.

**Join and leave chimes** (`fluxer_app/src/features/voice/events/VoiceStateUpdate.ts:120-158`):
- A join chime plays when a connection_id newly enters my channel. Duplicates within 2000 ms are suppressed.
- Otherwise a leave chime plays.
- The sound files are `user-join.mp3`, `user-leave.mp3`, `mute`, `unmute`, `deaf`, `undeaf`, `voice-disconnect`, `viewer-join` and `viewer-leave` (`fluxer_app/src/features/notification/utils/SoundUtils.ts:1-84`).

## 2. LiveKit room options

**livekit-client is vendored**: `fluxer_app/pkgs/livekit-client`, version **2.22.3**, `@livekit/protocol` 1.51.0, `protocolVersion = 17` (`src/version.ts`). See `VENDORING.md` for the fork changes, which include a `createEngine` seam for the mesh.
- Upstream defaults (`src/room/defaults.ts`): `singlePeerConnection: true` (uses the v1 rtc path with a v0 fallback), `stopMicTrackOnMute:false`, `audioPreset: music`, `dtx:false`, `red:true`.
- `livekit-server-sdk` on the API is 2.19.0 (`pnpm-workspace.yaml:116`).

**Room options** (`fluxer_app/src/features/voice/engine/v2/VoiceEngineV2AppConnectionHostAdapter.ts:152-208`):
- `adaptiveStream: false`
- `dynacast: true`
- `webAudioMix: {audioContext: shared}` (falls back to `true`)
- `publishDefaults: {screenShareEncoding:{maxBitrate, maxFramerate:30, priority:'high'}, ...video defaults}`
- `subscriberVideoCodecExclusions`, `h264HardwareProfiles`
- `e2ee: {keyProvider, worker}` when an `e2ee_key` is present
- Connect options: **`{autoSubscribe: false}`**, asserted at `:202-208`.
- Connect order (`:611-630`): `keyProvider.setKey(e2eeKey)`, then `room.setE2EEEnabled(true)`, then `room.connect(endpoint, token)`. A key failure aborts the join.

**Subscriptions**:
- Microphone tracks are subscribed on `TrackPublished` with `setSubscribed(!effectiveDeaf)` (`fluxer_app/src/features/voice/engine/VoiceRoomEventBinder.ts:588-612`).
- Camera, screen share and screen-share audio start unsubscribed. They are subscribed only when watched, through `VideoSubscriptionManager.ts:176,196`, `ScreenShareSubscriptionManager.ts`, and `PublicationSubscriptionManager.ts` (IntersectionObserver visibility, `rootMargin '50px'`).
- Deafen: microphone publications get `setEnabled(false)` and `setSubscribed(false)`. Undeafen subscribes and enables them again. See `v2/VoiceEngineV2AppMediaExecutionAdapter.tsx:1610-1631`.

**E2EE**:
- `fluxer_app/src/features/voice/engine/VoiceE2EEKeyProvider.ts` uses `ExternalE2EEKeyProvider`, which has `sharedKey:true, ratchetWindowSize:0, failureTolerance:-1` (`pkgs/livekit-client/src/e2ee/KeyProvider.ts:59-77`).
- The key is passed as a **string**. `createKeyMaterialFromString` runs PBKDF2 over the UTF-8 bytes of the string; it does not base64-decode it first. Derivation is SHA-256, 100000 iterations, salt `"LKFrameEncryptionKey"` (`e2ee/constants.ts:23`, `utils.ts:43-89`).
- Key origin (`fluxer_gateway/src/guild/voice/guild_voice_e2ee.erl`): the gateway generates 32 random bytes, base64url without padding (`:200-204`), one key per channel.
- **E2EE is not on by default.** It is enabled only when the guild has the `VOICE_E2EE` feature, or when the rollout flag `voice_e2ee_scope` is `platform_wide`. The default is `guild_feature_only` (`gateway_rollout_config.erl:69-74`; DMs require platform_wide).
- A key is handed out only to sessions with `e2ee_capable`.
- A non-capable, non-bot client is **rejected with VOICE_E2EE_REQUIRED** when every current member of the channel is capable (`guild_voice_e2ee.erl:76-145`, `guild_voice_connection_join.erl:49-93`).
- If a non-capable client is already in the channel, capable joiners still encrypt. The UI then shows the channel as "broken" (`fluxer_app/src/features/voice/state/ChannelE2EEStatus.ts:38-67`).
- Recommendation: implement Rust E2EE with a shared-key KeyProvider using the key string's bytes, and set `e2ee_capable: true` in IDENTIFY.

**packages/voice_engine_v2** is a platform-agnostic reducer, runtime and port layer that is shared with desktop. Its exports are `./bridge` and `./ports`.
- `src/protocol/commands.ts:28-98` defines `VoiceEngineV2Command`: `gateway.voiceState.write/clear`, `connection.connect/disconnect`, `microphone.publish/unpublish/setEnabled`, `camera.*`, `screen.*`, `screenAudio.*`, `outputDevice.set`, `participantVolume.set`, `remoteTrackSubscription.set`, `data.publish`, `stats.collect`, `devices.*`, `nativeCapture.*`, `nativeAudioTap.*`, `nativeFrameSink.*`, `e2ee.setEnabled`, `timer.*`, `lifecycle.teardown`, and so on.
- `src/protocol/events.ts:64+` defines the matching `*Requested/*Succeeded/*Failed` events plus `room.participantJoined/Left`, `room.trackPublished/Muted`, etc.
- Key types in `src/protocol/types.ts`: `VoiceEngineV2ConnectOptions{url, token, e2eeKey?: ArrayBuffer|null, metadata?}` (`:117`), `VoiceEngineV2MicrophoneOptions{deviceId?, echoCancellation?, noiseSuppression?, autoGainControl?, maxBitrateBps?}` (`:164`), and `VoiceEngineV2DataOptions{payload, reliable?, topic?, destinationIdentities?}` (`:290`).
- Fixtures live under `fixtures/event_logs/*.json`.

## 3. Audio publish

**Publish options** (`fluxer_app/src/features/voice/utils/AudioPublishOptions.ts:6-50`):
- Microphone: `{audioPreset:{maxBitrate, priority:'high'}, dtx:false, red:true, forceStereo}`.
- `maxBitrate` is the channel bitrate. Values from 8 to 512 are treated as kbps, and the result is clamped to 8000–510000.
- The default channel bitrate is 64000. Maximums: 96000 standard, 128k/256k/384k with guild features `AUDIO_BITRATE_*` (`packages/constants/src/LimitConstants.ts:8-14`, `GuildConstants.ts:146-174`).
- Stereo needs bitrate ≥64000, `stereoCapture`, and a profile other than 'voice'.
- Screen-share audio: 128000, stereo, red, dtx false, source `screen_share_audio`, stream `'screen_share'`.

**Publish sequence** (`v2/VoiceEngineV2AppMediaExecutionAdapter.tsx:976-1001`):
- `createTracks({audio:{...capture, processor}})`, then `track.mute()`, then `publishTrack`, then mute or unmute according to state.
- Capture options (`:621-635`): `echoCancellation`, `noiseSuppression` (browser NS only for the 'standard' backend), `autoGainControl`, `voiceIsolation:false`, and `channelCount:{ideal:2}` when stereo.
- Track sources are `'microphone'`, `'camera'`, `'screen_share'` and `'screen_share_audio'` (`packages/voice_engine_v2/src/policies/voiceStats.ts:9-15`).

**Processing** (`fluxer_app/src/features/voice/utils/VoiceProcessingProfile.ts:36-80`):
- Mode `voice` (default): echo cancellation on, AGC from setting, NS backend auto (default `rnnoise`), content hint 'speech'.
- Mode `studio`: everything off, hint 'music', VAD gate off.
- Mode `custom`: the user picks each setting.
- NS backends: `none|standard|gate|speex|rnnoise|gtcrn|deep_filter` (`fluxer_app/src/features/voice/utils/noise_suppression/NoiseSuppressionBackends.ts:3-11`). All but `standard` and `none` are AudioWorklets inside `VoiceInputGraph` (`fluxer_app/src/features/voice/utils/VoiceInputProcessor.ts`). The graph is suppression slot, then gate, then input volume gain (0–200%), then soft clip.

**Voice activity vs push-to-talk**:
- `Keybind.transmitMode` is `'voice_activity'` by default (`fluxer_app/src/features/input/state/InputKeybind.ts:929`), or `'voice_push_to_talk'`.
- PTT release delay: default 20 ms, range 20–2000 (`input_keybind/KeybindSyncCodec.ts:22-27`). UI options are 20/100/250/500/1000/1500/2000.
- The VAD is a **sample-level gate worklet**, `voiceGateProcessor.worklet.js` (`utils/VoiceActivityGate.ts`). It silences audio and the track stays published.
  - Auto mode tracks a noise floor (10th percentile over 2 s × 1.5) and uses 10 ms lookahead, 5 ms attack, 20 ms release, and a hold of `SPEAKING_LOCAL_RELEASE_MS=180`.
  - In manual mode the threshold comes from `getLocalSpeakingThresholdRms(vadThreshold)`. Slider 0..50..100 maps to RMS 0.0003 (log) → 0.008 → 0.04 (`engine/VoiceSpeakingThreshold.ts:3-47`).
  - The gate is active only for voice_activity, when the mode is not studio and capture is not stereo (`VoiceInputProcessor.ts:58-64`).
- PTT and self-mute both use **`publication.mute()` (LiveKit track mute), not unpublish** (`:446-501,550-571`).
- `disableMicrophone` unpublishes (`:1055-1083`). It is used for permission loss and teardown.
- Self-mute is sent to the gateway as `self_mute`. When PTT is not held, the client sends `self_mute:true` (`:485-490`).
- Effective mute = server mute ∨ server deaf ∨ self mute ∨ self deaf. Effective deaf = server deaf ∨ self deaf (`engine/VoiceEffectiveAudioState.ts:32-43`). Deafen implies a muted mic.

**Per-user volume** (`fluxer_app/src/features/voice/state/ParticipantVolume.ts`):
- Range 0–200%, default 100. Stored in persisted store `'ParticipantVolume'` with keys `volumes{userId}` and `localMutes{userId}` (`:87,100-155`). There is also per-connection volume `connectionVolumesByLocalConnectionId` (not persisted).
- Gain curve (`fluxer_app/src/features/voice/utils/VoiceVolumeUtils.ts:20-35`):
  - ≤100%: `10^(((p-100)/100)*1.2)`
  - >100%: `4^((p-100)/100)`
  - user × connection × output gains are multiplied, then the auto playback boost is applied.
- `track.setVolume()` applies the result. Local mute or deafen applies `pub.setEnabled(false)` (`:177-235`).
- Auto-boost: quiet remote speakers get up to ×3 toward target RMS 0.09 (`engine/VoiceParticipantStateMachine.ts:52-60`).
- No attenuation or ducking exists. PRIORITY_SPEAKER and USE_VAD permissions exist but the client does not use them.

**Output device**: `VoiceSettings.outputDeviceId` (default `'default'`). `engine/VoiceOutputDeviceSync.ts` applies it, and sound effects use `AudioContext.setSinkId`.

**Entrance sounds**:
- After connecting, the joiner POSTs `/voice/channels/:id/entrance-sound {sound_id}` (`MediaExecutionAdapter.tsx:1380-1404`).
- Other clients receive `ENTRANCE_SOUND_PLAY {user_id, channel_id, guild_id?, sound_id, hash, url, duration_ms, content_type}` (`events/EntranceSoundPlay.ts:11-20`). They fetch the file and play it locally, sequenced after the join chime.
- Gain = listener per-user volume (`EntranceSoundListenerPrefs`: `volumes` and `localMutes`) × output volume × master volume.

## 4. Speaking indicators

- **Remote**: speaking = LiveKit `isSpeaking` (from ActiveSpeakersChanged, `VoiceRoomEventBinder.ts:578-587`; `VoiceEngineV2AppParticipantAdapter.ts:195-206`) **OR** a local audio-level detector `isAudioLevelSpeaking` (`v2/VoiceEngineV2AppSelectors.ts:291-297`).
- The detector (`v2/VoiceEngineV2AppRemoteSpeakingAdapter.ts`, `engine/VoiceSpeakingDetection.ts`):
  - an AnalyserNode with fftSize 512 and smoothing 0.2, sampled every 50 ms;
  - threshold `getRemoteSpeakingThresholdRms(vadThreshold)` = 0.002 / 0.006 / 0.035 RMS at slider 0/50/100;
  - 30 ms attack and 220 ms release (`VoiceSpeakingThreshold.ts:9-11,51-72`).
- The display suppresses speaking when the user is self-muted, permission-muted or server-muted (`fluxer_app/src/features/voice/components/VoiceParticipantDisplayState.ts:52-58`).
- **Self**: `VoiceSpeakingMeter` runs on the local processed (post-gate) mic track with the same remote threshold. It is suppressed when the user is deafened, self-muted, has no mic publication, or the publication is muted (`MediaExecutionAdapter.tsx:1689-1749`; `engine/VoiceLocalSpeakingGate.ts`).
- **Soundboard and entrance sounds** mark the sender as speaking for the clip duration + 80 ms (`engine/VoiceSoundEffectPlayback.ts:17,115-130,168-187`).

## 5. Soundboard (fork)

**Endpoints** (`fluxer_api/src/api/guild/soundboard/SoundboardController.ts`, `SoundboardSendController.ts`):

| Method and path | Body / response |
|---|---|
| GET `/soundboard-default-sounds` | array of sounds (currently empty) |
| GET `/guilds/:gid/soundboard-sounds` | `{items: Sound[]}` |
| GET `/guilds/:gid/soundboard-sounds/:sid` | |
| POST `/guilds/:gid/soundboard-sounds` | `{name 2-32, sound: base64 or data URI of mp3/ogg/m4a/wav ≤20 MiB, volume? 0..1, emoji_id?, emoji_name?}` |
| PATCH `/guilds/:gid/soundboard-sounds/:sid` | `{name?, volume?, emoji_id?, emoji_name?}` |
| DELETE `/guilds/:gid/soundboard-sounds/:sid` | 204 |
| POST `/channels/:cid/send-soundboard-sound` | `{sound_id, source_guild_id?}`, returns 204 |

- Create requires CREATE_EXPRESSIONS. Modify and delete go through the expression ownership check.
- Send rate limit: **10 per 10 s per user** (`fluxer_api/src/api/rate_limit_configs/ChannelRateLimitConfig.ts:175-179`). The client applies a cooldown on HTTP 429 using retry-after, with a 2000 ms fallback (`fluxer_app/src/features/voice/commands/SoundboardCommands.ts:110-128`).
- Limits (`packages/constants/src/SoundboardConstants.ts`): duration 100 ms–30 s, at most 200 sounds per guild.

**Sound object** (`packages/schema/src/domains/guild/GuildSoundboardSchemas.ts:18-30`): `{sound_id, guild_id|null, name, volume 0..1, emoji_id|null, emoji_name|null, user_id|null, available, duration_ms, content_type|null, url|null}`.
- URL: `${Config.endpoints.media}/soundboard-sounds/${guildId}/${hash}.${ext}` (`fluxer_api/src/api/guild/soundboard/SoundboardMappers.ts:14-22`).

**Send permissions** (`SoundboardSendService.ts`):
- The channel must be GUILD_VOICE.
- The user needs CONNECT | SPEAK | USE_SOUNDBOARD (bit 42) and must be in voice in that channel.
- A cross-guild sound also needs USE_EXTERNAL_SOUNDS (bit 45) and membership in the source guild (`packages/constants/src/ChannelConstants.ts:205-207`).

**Gateway events**:
- `GUILD_SOUNDBOARD_SOUND_CREATE` and `_UPDATE` carry the Sound object. `_DELETE` carries `{guild_id, sound_id}` (`SoundboardService.ts:164,205,236-240`).
- `VOICE_CHANNEL_EFFECT_SEND` is sent to every user in the channel, **including the sender** (`SoundboardSendService.ts:80-102`). Payload: `{channel_id, guild_id, user_id, sound_id, source_guild_id, sound_volume, emoji_id, emoji_name, url, duration_ms, content_type}`. The client handler is `events/VoiceChannelEffectSend.ts`.

**Playback** (`fluxer_app/src/features/voice/engine/SoundboardPlaybackEngine.ts`):
- Each client downloads the file and plays it locally in its own AudioContext. **Nothing is published to LiveKit.**
- Skip conditions: soundboard disabled, the sender muted for soundboard, effectively deafened, or streamer mode.
- gain = sound.volume × `soundboardVolume`/100 × outputVolume/100 × master volume, clamped to ≤3.
- The decoded-buffer cache holds 32 entries.

**Settings**: `VoiceSettings.soundboardSoundsEnabled` (true) and `soundboardVolume` (100, range 0–100). Per-sender mute is in store `'SoundboardListenerPrefs'.localMutes`.

**Favourites** (`fluxer_app/src/features/voice/state/SoundboardFavorites.ts`): up to 100 keys of the form `"<guildId|default>:<soundId>"`. They are synced to user preferences through field `soundboardPicker` (proto `SoundboardPickerStateSchema.favoriteSoundKeys`).

Guild lists are fetched lazily with GET (`fluxer_app/src/features/voice/state/GuildSoundboard.ts:79,113`).

## 6. Data-channel protocols

**Codec negotiation** (`fluxer_app/src/features/voice/engine/ScreenShareCodecNegotiation.ts`)
- Topic `fluxer.rtc.codec-negotiation.v1`, sent reliably, as UTF-8 JSON of at most 16 KiB (`:56-66,756-765`).
- **Op 1 SELECT_PROTOCOL** (`:68-79,644-659`):
```json
{"op":1,"d":{"protocol":"livekit","data":{"mode":"livekit-sfu"},
 "codecs":[{"name":"opus","type":"audio","payload_type":120,"priority":1000,"encode":true,"decode":true},
  {"name":"AV1","type":"video","payload_type":101,"rtx_payload_type":102,"priority":5000,"encode":false,"decode":false},
  {"name":"H265",...105/106,4000},{"name":"H264",...103/104,3000,"decode":true},
  {"name":"VP9",...109/110,2000},{"name":"VP8",...107/108,1000,"decode":true}],
 "rtc_connection_id":"rtc_<uuid>","experiments":[]}}
```
- Codec table: `fluxer_app/src/features/voice/utils/ScreenShareCodecSelection.ts:37-41,145-168`. Validation (`:252-289`) requires: name in opus/AV1/H265/H264/VP9/VP8; type matching the name; integer payload types ≤255; priority ≤65535; a codec list of 1–16 entries; and `rtc_connection_id` either a string of 1–256 characters or null.
- **Op 14 SESSION_UPDATE**, `{video_codec, media_session_id, reason, codecs}`, is sent only by sharers (`:81-89,743-754`).
- Timing:
  - Clients publish op 1 when they bind the room ('connected'), on every ParticipantConnected, and on Reconnected (`:551-587`).
  - On the first op 1 received from each identity, a client re-sends its own op 1 once (`:680-687`).
  - A remote participant counts as **"unknown" when it has sent no advertisement within `SCREEN_SHARE_CODEC_ADVERTISEMENT_GRACE_MS = 3000`** of first being seen (`ScreenShareCodecSelection.ts:13,170-179`).
  - Unknown participants restrict sharers to H264/VP9/VP8, with VP8 as last resort (`:212-224`).
  - Codec changes are suppressed for 10000 ms.
- Once a sharer is publishing, only viewers count. A viewer is a participant whose voice state `viewer_stream_keys` includes the stream key or is undefined (`:457-499`). Not-yet-published shares count every participant.
- **What a voice-only client must do:** listen on the topic. Publish op 1 on connect, on each ParticipantConnected and on Reconnected, and answer the first op 1 from each identity. Advertise opus with encode and decode true, and every video codec with `encode:false`. Set `decode:true` only for codecs it can decode; with no video at all, `decode:false` everywhere is valid. It can ignore op 14.

**Other topic**: `fluxer.rtc.screen-share-migration.v1` (`fluxer_app/src/features/voice/engine/ScreenSharePublicationMigration.ts:30-90`).
- Ops: 1 CANDIDATE, 2 READY, 3 COMMIT, 4 ABORT, 5 BREAK. Messages are at most 4096 bytes.
- READY acks are sent only by viewers that received the candidate track, so a voice-only client can ignore this topic.
- No other `publishData` users exist; the only other path is the generic `data.publish` in `v2/VoiceEngineV2AppLiveKitExecutionAdapter.ts:454-481`.

## 7. Voice UI inventory

**Sidebar** (`fluxer_app/src/features/app/components/layout/`):
- `VoiceParticipantsList.tsx`
- `VoiceParticipantItem.tsx` (device icon from `is_mobile`, `:202`)
- `GroupedVoiceParticipant.tsx` (multiple devices)
- `VoiceStateIcons.tsx`
- `CollapsedCategoryVoiceParticipants.tsx`
- `VoiceChannelUserCount.tsx`
- `ChannelItem.tsx`
- `UserArea.tsx`, which hosts `fluxer_app/src/features/voice/components/VoiceConnectionStatus.tsx`

**Connection panel** (`fluxer_app/src/features/voice/components/voice_connection_status/`):
- `VoiceConnectionStatusInner.tsx` shows "Connecting...", "Disconnected", "Connection failed" with Try again and Dismiss, "Ping: {n}ms", "Measuring latency...", "Jump to …", and the "Show call avatars" and "Show connection ID" toggles.
- Ping is the LiveKit signal RTT `engine.client.rtt`, sampled every 2000 ms (`v2/VoiceEngineV2AppStatsHostAdapter.ts:156,700-715`).
- `VoiceDetailsPopout.tsx` shows ping graph, average ping, endpoint copy, duration, participants, send/receive bandwidth. Its strings are in `shared.ts`.
- `LocalParticipantControls.tsx`, `AudioProcessingButton.tsx` and `AudioProcessingModal.tsx`.

**Control bar** (`fluxer_app/src/features/voice/components/VoiceControlBar.tsx:655-994`): soundboard, mute with input settings, deafen with output settings, camera with settings, screen share with menu, more options, disconnect, stop watching.

**Call view** (`fluxer_app/src/features/voice/components/`): `VoiceCallView.tsx`, `VoiceCallLayoutContent.tsx`, `VoiceGridLayout.tsx`, `VoiceParticipantTile.tsx` (plus `voice_participant_tile/*`), `CompactVoiceCallView.tsx`, `VoiceParticipantAvatarList.tsx`, `VoiceCallCornerControls.tsx`, `PiPOverlay.tsx`.

**DM calls**: `IncomingCallManager.tsx`, `IncomingCallUI.tsx`, and `fluxer_app/src/features/channel/components/channel_view/dm_channel_view/CallParticipantsRow.tsx`.

**Soundboard UI**: `SoundboardPopout.tsx`, `soundboard/SoundboardPicker.tsx`, `SoundboardEffectEmoji.tsx` (emoji over the sender's tile).

**Participant context menu**: `fluxer_app/src/features/ui/action_menu/VoiceParticipantContextMenu.tsx` (has "Move to", `:41,168`), `items/VoiceParticipantMenuData.tsx:226-1360`, and the mobile `fluxer_app/src/features/voice/components/bottomsheets/VoiceParticipantBottomSheet.tsx`. Items:
- Profile: View profile, Mention, Message / Open DM, Change friend nickname, Start voice call, Add note.
- Volume and local controls: User volume (0–200), Connection volume, Entrance sound submenu (Mute entrance sound, Entrance sound volume), Mute playback (local mute), Mute soundboard, Disable video locally, Show non-video participants.
- Layout: Focus or unfocus (this person or this device), Pop out user or camera, Preview camera, Collapse devices / "N more devices", Copy device ID.
- Self, per device: Mute device, Deafen device, Turn off device camera or stream, Disconnect device, Mute/Unmute all devices, Deafen/Undeafen all devices, Turn off all cameras, Disconnect all devices, Voice & video settings.
- Moderation: Community mute and Community deafen, via `GuildMemberCommands.update(guildId, uid, {mute|deaf})`. Disconnect via `{channel_id:null, connection_id}`. Move to, Timeout or remove timeout, Kick, Ban, Change nickname.
- Relationship: Add / Remove / Accept / Ignore friend, Block / Unblock.
- Debug: Debug user, Copy user ID.
- Stream menu (`VoiceParticipantStreamMenuBuilder.tsx`): Watch / Stop watching, Stream volume, Mute playback, Pop out stream, Copy stats JSON.

**Stats for nerds**: `useStatsForNerds.ts`, `fluxer_app/src/features/voice/utils/VoiceStatsForNerdsPresenter.ts`, `StatsForNerdsCopy.ts`, `StatsForNerdsCopyDescriptors.ts`.

## 8. Voice settings (store: `fluxer_app/src/features/voice/state/VoiceSettings.ts:432-506`, persisted under key `'VoiceSettings'` at `:611-690`)

| Field | Default | Notes |
|---|---|---|
| inputDeviceId | 'default' | |
| outputDeviceId | 'default' | |
| videoDeviceId | 'default' | |
| inputVolume | 100 | 0–200 |
| outputVolume | 100 | 0–200 |
| echoCancellation | true | |
| autoGainControl | true | |
| noiseSuppressionBackendPrefV1 | null | resolves to 'rnnoise' |
| stereoMicrophonePrefV1 | null | |
| voiceProcessingMode | 'voice' | also `voiceProcessingModeByDeviceLabel` ({}, at most 16) |
| vadThreshold | 50 | 0–100 |
| vadAutoSensitivity | true | |
| showVoiceConnectionAvatarStack | true | |
| showVoiceConnectionIdPrefV2 | true | |
| showConnectionVolumeControls | false | |
| soundboardSoundsEnabled | true | |
| soundboardVolume | 100 | |
| prioritizeSpeakingParticipants | false | |

Video and screen-share fields: cameraResolution 'medium', mirrorCamera true, screenshareResolution 'medium', videoFrameRate 30, streamingMode 'screenshare', hideStreamPreview false, muteStreamAudio false, shareApp/Desktop/DeviceAudio true, preferredVideoCodec and preferredScreenShareCodec 'auto', screenShareAv1OptIn and HevcOptIn false, screenShareBitrate null, the linuxAudioCapture* flags, backgrounds, and others.

Stored elsewhere:
- Transmit mode, PTT key and release delay: store `'Keybind'` (`fluxer_app/src/features/input/state/InputKeybind.ts:146,929,933`). Voice keybind actions (`:681-921`): voice_toggle_mute, voice_toggle_deafen, voice_push_to_talk, voice_push_to_talk_priority, voice_push_to_mute, voice_priority_vad, voice_toggle_vad, voice_toggle_soundboard, voice_disconnect, voice_switch_channel, voice_toggle_camera, voice_answer_call, voice_decline_call, voice_start_dm_call, voice_toggle_compact_call_view.
- Self mute/deaf persistence: store `'LocalVoiceState'` (`persistedSelfMute`, `persistedSelfDeaf`, …; `LocalVoiceState.ts:243-251`).
- New-device alerts: `NewDeviceMonitoring.suppressAlerts`.

UI: `fluxer_app/src/features/user/components/modals/tabs/UserVoiceTab.tsx:200-756`. Sections:
- Input/Output devices
- Volume (input, output; 0–200)
- Voice processing radio (voice / studio / custom) with PTT switch, shortcut, release delay, AGC; custom adds auto threshold, threshold slider, NS backend, stereo mic, echo cancellation
- Mic test
- Entrance sound
- Soundboard (play sounds, volume)
- Show connection IDs

Search index (`fluxer_app/src/features/user/components/settings_utils/search_index/VoiceVideoIndex.ts`): `voice-video-new-device-alerts`, `-connection-volume-controls`, `-automatic-gain-control`, `-screen-share-codec`, `-screen-share-av1-opt-in`, `-screen-share-hevc-opt-in`, `-screen-share-preview-behavior`, `-screen-share-encoder-controls`.

Advanced controls (`advanced_settings_tab/AdvancedVoiceControls.tsx`): NewDeviceAlertsControl and ConnectionVolumeControlsControl.

## 9. Status API

**Builder**: `fluxer_app/src/features/platform/utils/DesktopVoiceStatusBridge.ts:65-144`.
- It reads `resolveVoiceConnectionProjection()` (connected / connecting / reconnecting, guildId, channelId).
- From `LocalVoiceState` it reads `getSelfMute/Deaf/Video/Stream`.
- It also reads `resolvePresenceStatus()`, `MediaEngine.connectionId`, and `MediaEngine.getAllVoiceStatesInChannel(guildId ?? '@me', channelId)`.
- Per connection it calls `resolveVoiceParticipantDisplayState` (LiveKit participant + VoiceState + permission mute).
- It merges per user: speaking, camera and streaming are OR-ed across devices; mute and deaf come from the local connection.
- Sort order: self first, then displayName, then userId.

**Types** (`packages/desktop_ipc/src/DesktopBridgeTypes.ts:329-364`):
```ts
VoiceStatusParticipant { userId; username; displayName; avatarUrl: string|null; isSelf; speaking; selfMute; selfDeaf; serverMute; serverDeaf; cameraOn; streaming }
VoiceStatusChannel { guildId: string|null; guildName: string|null; channelId; channelName: string|null; participants }
VoiceStatusPayload { connectionState: 'disconnected'|'connecting'|'connected'|'reconnecting'; connected; selfUserId: string|null; presenceStatus: string|null; selfMute; selfDeaf; selfVideo; selfStream; channel: VoiceStatusChannel|null }
```

**Server**: `fluxer_desktop/src/main/StatusApi.ts:26-40`.
- Bound to 127.0.0.1. Port 21863 (stable), 21864 (canary), 21865 (development).
- Path `/status`, as a WebSocket push or a one-shot GET. Clients authenticate with `?token=`.
- Protocol version 1, heartbeat every 15 s. The GET response is the hello message plus `voice_status`.

## 10. LiveKit server deployment

`k8s/30-livekit.yaml`:
- Image **`livekit/livekit-server:v1.12.0`**.
- Config: `port: 7880`, `rtc.tcp_port: 7881`, `rtc.udp_port: 7882` (single UDP mux port, not a range), `use_external_ip: true`.
- STUN servers stun.l.google.com:19302 and stun1.l.google.com:19302.
- **No TURN** and no codec overrides, so server defaults apply.
- Webhook goes to `http://api:8080/webhooks/livekit`. Media ports are exposed as hostPorts on one worker node.

`k8s/10-config.yaml:57-62`:
- `FLUXER_LIVEKIT_URL: https://fluxer.forked.io/livekit`. This is the endpoint clients receive and **it has a `/livekit` path prefix**; Caddy `handle_path /livekit/*` proxies it to livekit:7880 (`:159-161`). Make sure the Rust SDK keeps that path prefix when it builds the signalling URL.
- Single region: `{"id":"default",...}`.

The repo Helm chart uses the same tag v1.12.0 (`deploy/helm/fluxer/values.yaml:360-400`).

JS client 2.22.3 defaults to single peer connection with the `/rtc/v1` path and a v0 fallback. The Rust SDK's dual-PC `/rtc` path should also be accepted by server 1.12.
