# Flaxative — Unread counts design

Date: 2026-12-07. Status: **Built, server not deployed.** The two decisions in §0 are
Charles's (2026-12-06) and binding; everything else is this design's call, listed with its
alternative in §15. Charles is not asked before implementation and may overrule any of them
afterwards. The server half changed in review after this design was written (fork branch
`feat-unread-counts` at `1c8aafef2`): §5.1, §5.4, §6.1 to §6.5 are corrected to what was built,
and §16 says what was built on both sides and where it differs from the text above.

Charles, 2026-12-06: "Can we also have a number of messages in the community area that tells
us how many messages were sent in that community since we last checked?"

Decisions are marked like this:
- **[Charles]**: Charles decided it, and it is binding.
- **[our call]**: this design chose it. The recommended answer and the alternative are in §15.

Paths:
- Client paths are relative to `origin/settings` at `b4e5f8c86`.
- `fork:` paths are in Charles's server fork `charles/fluxer`, read in the checkout
  `~/src/fluxer-activities` at `origin/main` = `7cc3023b6` (the deployed build; member cosmetics
  merged). That checkout is read only.
- "Original" means the fork's web client, `fork:fluxer_app` at the same commit.

Evidence: every claim about the server, the original or the client was read in the source at
those commits. Things nobody could verify without a running server are marked *(unverified)*
and listed again in §14.

---

## 0. Decided

Charles, 2026-12-06 **[Charles]**:

1. **The server fork counts, not the client.** The fork (`charles/fluxer`) gains an unread
   message count, sent with the read states in READY and kept current over the gateway, so the
   number is right after a restart. A Fluxer server that does not advertise it shows no
   number.
2. **The number replaces the unread pill** on the community icon in the server rail (the pill
   on the left edge). It is not a second badge. The red mention badge keeps its meaning.

### Six findings that change the picture (read before §5)

1. **The server already counts unread messages on demand, for forums.**
   `fork:fluxer_api/src/api/channel/services/thread/ThreadRpcData.ts:131-160`
   (`loadForumUnreads`) lists the messages after the read marker with a cap
   (`FORUM_UNREAD_COUNT_CAP = 25`) and answers the length. This design does the same for
   community channels with a cap of 100, through a leaner query (§6.2). No counter is written
   when a message is sent.
2. **A read state exists only for a channel the user has read or was mentioned in.**
   - READY's `read_states` come from one partition read, `listReadStates`
     (`fork:fluxer_api/src/api/read_state/ReadStateRepository.ts:74-77`).
   - Flaxative shows a channel that was never read as unread as soon as it has a message
     (`crates/flaxative-core/src/read_state.rs:407-420`).

   So READY cannot carry a count for every unread channel: a channel without a row has
   nowhere to put it. The design adds one small route for those (§5.4).
3. **The API does not know at session start which channels the user may view.** The session
   RPC answers guild ids only (`fork:fluxer_api/src/api/rpc/RpcService.ts:1091-1093`); the
   gateway adds the guilds and their channels. A read state can outlive the user's access to
   its channel. A count must therefore be authorised, or it tells a removed moderator how busy
   the moderators' channel is (§6.3).
4. **Acknowledging a channel checks no permission**
   (`fork:fluxer_api/src/api/channel/controllers/MessageController.ts:576-611`). So
   `MESSAGE_ACK` does not get a count in this design: anyone could ack any channel id and read
   the count back. The client does not need it (§7.3).
5. **Sending a message already marks the channel read for its author**
   (`fork:fluxer_api/src/api/channel/services/message/MessagePersistenceService.ts:550-565`,
   and the client's own `MESSAGE_CREATE` rule, `read_state.rs:83-93`). "Messages from others
   only" is therefore true without looking at authors, except after "Mark as unread" (§15 D1).
6. **In a community of more than 250 members the gateway sends no `MESSAGE_CREATE` to a
   session that is not looking at it**, only `PASSIVE_UPDATES` with the channels' newest
   message ids every 30 s (`fork:fluxer_gateway/src/session/session_passive.erl:111-134`,
   `fork:fluxer_gateway/src/guild/guild_passive_sync.erl`). There the client cannot count on
   its own and asks the server again (§7.4). Charles's communities are under that size, so for
   him every message arrives live.

## 1. Goal

On an instance that runs the fork, a community icon in the rail whose community has unread
messages shows, where the white unread pill is today, a small white tab holding **how many
messages are unread in that community**: the sum over the channels that make the pill show
today. It reads "1" to "99", then "99+". It is right when the app starts, it follows live
messages, deletions and acknowledgements (here or on another device), and it goes away when
the community is read.

On any other server, and whenever a count is not known, the rail shows today's pill.

### Non-goals

- **A number anywhere else.** Channel rows keep their dot. DMs keep their pill; their red
  badge already counts unread messages (a DM message raises `mention_count`,
  `fork:fluxer_api/src/api/channel/services/message/ReadStateHelpers.ts`). A collapsed account
  group's DM button keeps its plain pill (§8.4).
- **The web app.** The fork's web client does not draw the number and does not ask for it.
- **Threads.** The pill does not look at threads today (§3.2), so the number does not either.
- **A setting.** There is no switch for it (§15 D10).
- **Counts above 100.** The server stops counting at 100.
- **Persisting counts in the client.** The server is the memory.
- **Any change to `mention_count`, to acknowledging, or to push notifications.**

## 2. Acceptance

Charles's checklist is `docs/acceptance/unread-counts.md`, written by the last task. In short,
with the fork deployed and a second account to write messages:

1. With Flaxative closed, the second account sends 3 messages in one channel of a community
   and 2 in another channel of it. Starting Flaxative shows "5" on that community's icon,
   where the pill was.
2. A sixth message arrives while Flaxative runs: the tab says "6" at once.
3. The second account deletes one of the unread messages: "5".
4. Opening one of the two channels (it is read): the tab shows what the other channel still
   holds. Reading that one too removes the tab.
5. Reading the community in the web app (or on another device) removes the tab in Flaxative.
6. More than 99 unread messages show "99+".
7. A muted channel's messages do not count. A muted community shows no tab (and no pill, as
   today). A mention in a muted channel still shows its red badge.
8. A mention shows both: the red badge (mentions) and the white tab (all unread messages,
   the mentioning ones among them).
9. "Mark as unread" on a message brings the tab back with the number of messages from that
   one on. "Mark as read" on the community removes it.
10. The selected community shows its tall bar, as today, and no tab.
11. A second account on an upstream server (or the fork before the deploy) shows plain pills.
    Nothing else changes there.
12. Restarting Flaxative shows the same numbers again.

## 3. What exists

### 3.1 The server (fork, `7cc3023b6`)

**Read states.**
- Table `read_states`, primary key `(user_id, channel_id)`, columns `message_id`,
  `mention_count`, `last_pin_timestamp`, and for thread rows `flags`, `guild_id`
  (`fork:fluxer_api/src/api/Tables.ts:785-789`,
  `fork:fluxer_api/src/api/database/types/ChannelTypes.ts:128-136`).
- The wire shape is `ReadStateResponse`: `id`, `mention_count`, `last_message_id`,
  `last_pin_timestamp`, `version`, and `flags` on thread rows
  (`fork:packages/schema/src/domains/gateway/GatewaySchemas.ts:44-51`,
  `fork:fluxer_api/src/api/read_state/ReadStateResponseMapper.ts`).
- READY: the session RPC loads them (`RpcService.ts:1636`) and maps them
  (`RpcService.ts:1179-1181`). The gateway passes the rows on; for a session without the
  threads flag it removes `flags` and nothing else
  (`fork:fluxer_gateway/src/session/session_manager_shard_drain.erl:312-360`), so an extra key
  on a row reaches the client.

**`mention_count`.**
- Raised by one guarded write per *mentioned* user, in a worker job for communities
  (`fork:fluxer_api/src/api/worker/tasks/HandleMentionChunk.ts:136`) and inline for DMs
  (`ReadStateHelpers.ts`), through `bulkIncrementMentionCounts`
  (`ReadStateRepository.ts:157-203`).
- Reset by an acknowledgement: `upsertReadState` and `bulkAckMessages` write `mention_count`
  with the new `message_id` (`ReadStateRepository.ts:119-155, 268-320`).
- So the existing counter costs one write per mentioned member. A counter of all messages on
  the same model would cost one write per member who can see the channel (§4).

**Acknowledging.**
- `POST /channels/{c}/messages/{m}/ack`, `POST /read-states/ack` (1 to 100 entries, answers
  the rows) and `POST /read-states/ack-bulk`
  (`fork:fluxer_api/src/api/read_state/ReadStateController.ts`, `MessageController.ts:576-611`).
- Each dispatches `MESSAGE_ACK {channel_id, message_id, mention_count, manual, version}` to
  the user's sessions (`fork:fluxer_api/src/api/read_state/ReadStateService.ts:242-264`).
- None checks that the user may view the channel.

**Messages.**
- Table `messages`, primary key `(channel_id, bucket, message_id)`, partition
  `(channel_id, bucket)`; a bucket is 10 days of snowflake time
  (`Tables.ts:790-795`, `fork:packages/snowflake/src/SnowflakeBuckets.ts:6-17`).
- `channel_message_buckets` lists the buckets of a channel that hold messages;
  `channel_state` holds `created_bucket`, `has_messages`, `last_message_id`,
  `last_message_bucket` per channel
  (`fork:fluxer_api/src/api/database/types/MessageTypes.ts:233-240`).
- "Messages after an id, oldest first, at most n" is an existing statement
  (`fetchMessagesAfterAscQuery`,
  `fork:fluxer_api/src/api/channel/repositories/message/MessageDataRepository.ts:103-113`).

**The database in production** is the Postgres key-value backend
(`fork:fluxer_api/src/api/database/PostgresKvQueryExecutor.ts`): one table, a row per logical
row, keyed `(table_name, row_key)`, with an index on `(table_name, row_key COLLATE "C")` and a
per-table index on `(partition_key, sort_id)` (lines 1047-1078, 1213). A range read inside a
partition with a limit is an ordered index walk (line 1485). No DDL runs for a logical table.

**Capabilities.**
- Discovery: `features.member_cosmetics`, next to `presence_activities` and `soundboard`
  (`fork:fluxer_api/src/api/instance/InstanceController.ts:140-142`).
- READY: `gateway_features()` lists `presence_activities` and `member_cosmetics`
  (`fork:fluxer_gateway/src/session/session_ready_dispatch.erl:165-180`).
- Identify flags reach the session RPC as booleans: `thread_channels_capable`,
  `guild_visits_capable` (`session_manager_shard_drain.erl:364-379, 421-433`,
  `RpcService.ts:331-332`, `fork:packages/schema/src/domains/rpc/RpcSchemas.ts:85`). The
  gateway accepts any non-negative integer as `flags` and tests bits
  (`fork:fluxer_gateway/src/gateway/gateway_handler_identify.erl:291-303`).

**Who may view a channel.** The API asks the gateway: `getViewableChannels({guildId, userId})`
answers the ids (`fork:fluxer_api/src/api/infrastructure/GatewayService.ts:832-840`).

### 3.2 The client

- `fluxer_proto::ReadState`: `id`, `mention_count`, `last_message_id`, `last_pin_timestamp`,
  `version` (`crates/fluxer-proto/src/models/read_state.rs:8-27`).
- `flaxative-core::read_state` keeps the markers (`ReadStates::by_channel`). Whether a channel
  is unread is derived: its `last_message_id` is newer than the marker
  (`has_unread_messages`, `read_state.rs:407-420`); `unread` leaves out muted channels
  (`read_state.rs:402-404`, `notif_settings::is_muted`, `notif_settings.rs:794`).
- READY replaces the markers; `MESSAGE_ACK` sets marker and mentions; the user's own
  `MESSAGE_CREATE` moves the marker; reading a channel acks it and sets the marker at once
  (`read_state.rs:57-169`). `PASSIVE_UPDATES` raises `last_message_id` (`apply_passive`,
  `read_state.rs:241-266`).
- A community's pill: `GuildRailItem::unread` is "any channel of `selectors::channel_tree`
  is `unread`", and `mentions` is the sum of their mention counts
  (`crates/flaxative-ui/src/screens/main/model.rs:773-800`). `channel_tree` holds the sidebar
  rows the user may view; threads are not rows
  (`crates/flaxative-core/src/selectors/sidebar.rs:74-76, 92-135`).
- The rail draws one slot per community (`crates/flaxative-ui/src/screens/main/guild_rail.rs`,
  `slot`, lines 731-801): rail 72 px wide, icon 44 px, slot 48 px high
  (`crates/flaxative-ui/src/theme/tokens.rs:671-679`).
  - Left edge: the indicator, 5.6 px wide in `text_primary`, rounded on the right. 40 px
    high when the community is selected, else 8 px when it is unread, else nothing.
  - Lower right of the icon: the mention badge (`widgets/badge.rs`, 20 px, `status_danger`).
  - Upper right: the voice badge.
  - The rail has no folders. With several accounts a group can be collapsed to its DM button,
    which then carries a pill and the sum of the mentions
    (`crates/flaxative-ui/src/screens/main/rail_model.rs:228-249`).
- Capabilities are per account in `Session`; the newest ones are trusted only from a live
  READY's `gateway_features` (`crates/flaxative-core/src/session.rs:157-200`).
- The client identifies with the constant `IDENTIFY_FLAGS = 14`
  (`crates/fluxer-proto/src/gateway/identify.rs:11-13`,
  `crates/fluxer-gateway/src/machine.rs:386-391`).

### 3.3 The original

The original has no count of unread messages on a community icon. Its "Unread badges" option
(`unread_badges` in the user's guild settings) chooses *which* channels show as unread; it is
a level, not a number (`fork:fluxer_app/src/features/app/components/layout/utils/ChannelUnreadState.ts:11-26`),
and is parked in `docs/parity/dailyuse.md` as "later (20)". The number is a fork and Flaxative
addition (§12).

## 4. How to count: three ways, and the one chosen

| | A. A counter per user and channel | B. A sequence number per channel | **C. Count on demand** |
|---|---|---|---|
| Per message sent | one guarded write per member who may view the channel | one write (the channel's counter) and a `seq` on the message row | **nothing** |
| Per acknowledgement | reset with the marker | read the acked message's `seq` | **nothing** |
| At READY | free (it is in the row) | one channel-state read per row, a subtraction | a bounded read per *unread* channel (§6.4) |
| Exact after a delete | no (needs a decrement per member) | no (a deleted unread message still counts) | **yes** |
| New storage | a column | a column on `messages`, one on `channel_state`, one on `read_states`; old messages have no `seq` | **none** |
| Needs to know who may view | at write time, for every member | no | at read time, for one user |

**C is chosen [our call].**
- A costs a write per member for every message: 5,000 writes for one message in a community
  of 5,000. It is the cost Charles asked to avoid.
- B is cheap but not exact after deletions, needs three columns and a rule for the messages
  that predate it, and still needs the permission check. It is the fallback if C ever proves
  too slow (§14).
- C writes nothing, needs no schema change and no migration, is exact, and is what the server
  already does for forum threads (finding 1). Its cost is paid only by a session that asks
  for it, only for channels that are unread, and is capped at 100 rows per channel.

## 5. The wire (fork additions)

All of it is absent on upstream servers. Nothing here changes an existing field.

### 5.1 The capability

- Discovery `/.well-known/fluxer`: `features.unread_counts: true`.
- READY: `"unread_counts"` in `gateway_features`.
- The client trusts only the READY entry, by the rule of `guild_tags`
  (`session.rs:181-190`): never from discovery alone, kept across a disconnect, `false`
  before the first READY, after a logout and when the instance changes. While it is `false`
  the client draws no number, ignores `unread_count` in any payload and sends no request of
  §5.4. There is no probe.
- **The off switch (server, as built).** The limit key `feature_unread_counts` (category
  Features, "Unread Counts" on the admin panel's Limits page), default 1. Set to 0 by a limit
  rule, per user (a rule with a trait filter) or for everyone:
  - that user's session data lists `unread_counts` in `disabled_gateway_features`, so READY's
    `gateway_features` does not list it, READY carries no count and runs no count at all;
  - `POST /read-states/unread-counts` answers 404, as an unknown route does, before the body is
    read;
  - at 0 for everyone, discovery says `features.unread_counts: false`; while anyone may still
    use it, discovery stays `true`.

  A session already connected keeps its READY's `gateway_features` until it reconnects; its
  route calls then get 404, which the client treats as §7.4 step 4 says (it stops asking for
  that session). Nothing is stored, so turning it back on loses nothing. The gateway lists the
  feature only when the API opts in, so a new API with an old gateway (or the reverse) lists
  nothing (the fork's `.forgejo/DEPLOY-unread-counts.md`, step 4 and section 7).

### 5.2 The identify flag

`GatewayIdentifyFlags.UNREAD_COUNTS = 1 << 30`. The gateway forwards it to the session RPC as
`unread_counts_capable: true`, exactly as `guild_visits_capable`. Only a session that sets it
makes the API count at READY, so the web app and bots pay nothing.

Bit 30 is far from upstream's bits (1 to 3), to stay clear of a future upstream flag; the
fork's `SYNC-NOTES.md` records it. Flaxative sets it for every server **[our call]** (§15 D8):
the gateway ignores bits it does not know.

### 5.3 The read state

`ReadStateResponse` gains two optional keys, present only in READY, only for a session with
the flag, and only on rows the server counted:

```text
unread_count:   integer 0..=100   messages in the channel newer than last_message_id;
                                  100 means "100 or more"
unread_through: snowflake string  the horizon: every message up to this id is in the count
```

- A row without `unread_count` says "not counted", never "zero".
- `unread_through` is the newer of the channel's `last_message_id` as the server stored it
  and the newest message counted. The client uses it to tell a message it must add from one
  the count already holds (§7.2).

### 5.4 The route

```text
POST /read-states/unread-counts
  body      {"channel_ids": [snowflake string, 1..=100 entries]}
  200       {"unread_counts": [
               {"channel_id", "last_message_id": id | null, "unread_count", "unread_through": id | null}
            ]}
```

- For each channel the user may get a count for (§6.3: a community channel, not a thread or a
  category, viewable, whose messages the user may read): the count after the user's read
  marker (`last_message_id`, `null` when there is no read state: then every message counts,
  up to 100). `unread_through` is `null` for a channel without messages. Without Read Message
  History, only the messages from the community's message history cutoff on are counted
  (`last_message_id` in the answer is still the user's marker).
- A channel is **left out** of the answer when it is unknown, a DM or group DM, a thread or a
  category, in a community the user is not in, not viewable, without Read Message History and
  without a history cutoff, age-restricted while the user may not open age-restricted
  channels, when a lookup or a gateway call for it failed or timed out (each fails closed), or
  when it was not counted within the route's deadline. There is no error that tells them
  apart.
- **One deadline for the whole request:** `UNREAD_COUNT_REQUEST_BUDGET_MS`, 2 s. The answer
  holds the channels counted by then, in request order; no gateway call or count starts after
  it.
- **Switched off** for the caller (`feature_unread_counts` at 0, §5.1): 404, as an unknown
  route, before the body is read.
- User sessions only (`LoginRequired`, `DefaultUserOnly`). Rate limit
  `READ_STATE_UNREAD_COUNTS`: 10 requests per 10 seconds.
- The route writes nothing.

### 5.5 What does not change

`MESSAGE_ACK`, `MESSAGE_CREATE`, `MESSAGE_DELETE`, `MESSAGE_DELETE_BULK`, `PASSIVE_UPDATES`
and the three ack routes are unchanged. "Kept current over the gateway" **[Charles]** is done
with these existing events (§7.2, §7.3).

## 6. The server design

### 6.1 Constants (`fork:packages/constants/src/UnreadCountConstants.ts`, new)

| Name | Value | Meaning |
|---|---|---|
| `UNREAD_COUNT_CAP` | 100 | the largest count; shown as "99+" |
| `UNREAD_COUNT_MAX_CHANNELS` | 100 | channels per request, and per READY |
| `UNREAD_COUNT_MAX_BUCKETS` | 64 | message buckets looked at per channel (about 21 months) |
| `UNREAD_COUNT_CONCURRENCY` | 8 | channels counted at once |
| `UNREAD_COUNT_READY_BUDGET_MS` | 1500 | the most READY waits for counts |
| `UNREAD_COUNT_VIEWABLE_TIMEOUT_MS` | 1000 | the most one gateway call ("viewable channels", a channel's permissions, the community's data) may take |
| `UNREAD_COUNT_REQUEST_BUDGET_MS` | 2000 | the most `POST /read-states/unread-counts` spends authorising and counting (added in review) |

### 6.2 The count (`MessageDataRepository.countMessagesAfter`)

```ts
countMessagesAfter(channelId, after: MessageID | null, cap: number, maxBuckets: number)
  : Promise<{count: number; through: MessageID | null}>
```

1. Read `channel_state` (one point read). No row, `has_messages` false or no
   `last_message_id`: `{0, null}`. With `after` and `last_message_id <= after`:
   `{0, last_message_id}`, and no message is read.
2. List the channel's buckets from `channel_message_buckets`, newest first, between
   `makeBucket(after)` (or `created_bucket`) and `last_message_bucket`, at most
   `maxBuckets + 1` (the existing `listBucketsDescFromIndex`; the callers pass
   `UNREAD_COUNT_MAX_BUCKETS`).
3. **The list is cut** (more than `maxBuckets` buckets hold unread messages): answer
   `{cap, last_message_id}` at once, and read no message. A channel unread for two years says
   "99+"; no id was read, so `through` is `last_message_id`.
4. Otherwise, for each bucket, newest first (the bucket of `last_message_id` always among
   them, even if the index has not caught up), until the cap: read at most `cap - count`
   message ids, newest first; in the bucket of `after`, only ids greater than `after`
   (`fetchMessageIdsLatestDescQuery`, `fetchMessageIdsAfterDescQuery`, new, the shapes of
   `fetchMessagesLatestDescQuery` and `fetchMessagesAfterDescQuery` selecting `message_id`).
   `through` is the newer of `last_message_id` and the first id read.

It maps no message, repairs nothing and writes nothing (unlike `listMessages`, which marks
empty buckets and advances the channel state).

**Queries and indexes.** No new table, column or index.
- Postgres KV: step 1 is a primary-key lookup; step 2 a range on the bucket key inside the
  channel's partition; step 4 the ordered walk
  `… WHERE table_name = $1 AND <partition and range> ORDER BY row_key … LIMIT $2`
  (`PostgresKvQueryExecutor.ts:1485`), bounded by `LIMIT`. They use the primary key and the
  indexes of §3.1.
- **Key-only message reads (as built).** The two message-id reads of step 4 are built with
  `Table.select({keyOnly: true})`, an **opt-in** path of the Postgres KV executor that selects
  `kv.row_key` only (statement names ending `_keys`) and rebuilds the rows from the key, so no
  message body (`row_data`) is read; a key that does not decode falls back to whole rows. Only
  these two reads set it, and the DSL refuses `keyOnly` for a select that needs a non-key
  column. Every other select of the API, including the existing key-column reads (the bucket
  index of every history fetch, the deletion reads, tables whose columns are all key columns),
  sends exactly the SQL and statement name it sent before (`PostgresKvKeyOnlyOptIn.test.ts`,
  against SQL recorded on the fork's `main`). The CQL path (Cassandra) is unchanged.
- Cassandra (dev): a clustering range inside one partition, with `LIMIT`.
- `selectCount` was considered for step 3 and rejected: `count(*)` has no limit, so one busy
  bucket would be counted to the end, and it is one query only if the planner calls the plan
  exact (`PostgresKvQueryExecutor.ts:1870-1884`).
- Pinned by `unread_count_queries_are_planned_by_postgres_kv`
  (`UnreadCountPostgresKvPlan.test.ts`): every statement of this section is planned without a
  scan, the message reads send `row_key`-only SQL, and their answers match the in-memory
  backend's.

### 6.3 Who gets a count (`UnreadCountService.authorise`)

One function, used by the route and by READY, with the rule of reading the channel's messages
(`GET /channels/{id}/messages`). A channel passes when all of these hold:

1. Its meta loads (`loadChannelMeta`, an in-process cache of 50,000 entries,
   `fork:fluxer_api/src/api/read_state/ReadStateChannelMeta.ts:23-56`), it has a `guild_id`,
   and its type is not a category and not a thread type.
2. The user is a member of that guild.
3. The channel id is in `getViewableChannels({guildId, userId})`. One call per guild
   concerned.
4. **Read Message History**, per channel, from the gateway's in-memory permissions
   (`getUserPermissions({guildId, userId, channelId})`, what a message read asks): with
   `VIEW_CHANNEL` and `READ_MESSAGE_HISTORY` the whole history counts. Without Read Message
   History, the community's `message_history_cutoff` (from `getGuildData`, once per
   community) is the floor: only messages from the cutoff on are counted (the count starts
   after the later of the marker and the last id before the cutoff); without a cutoff the
   channel is left out. Without `VIEW_CHANNEL` it is left out.
5. **The age gate.** `countFor` takes `nsfwAllowed` (`canUserAccessNsfwContent`). For a user who
   may not open age-restricted channels, a channel whose type a message read gates (text,
   announcement, voice, link, forum, media) passes only when it is not age-restricted
   as a message read decides (the channel's setting, else its category's, else the
   community's): its channel row and its parent's are read in one or two multi-key reads, the
   community's data once per community.

**Everything fails closed.** Each gateway call is bounded by
`UNREAD_COUNT_VIEWABLE_TIMEOUT_MS`; a call that fails or times out, a meta, membership or
channel-row read that fails, all leave the channel (or the community's channels) out.
**An abort signal is honoured** (READY's budget, the route's deadline): once it fires no
further meta lookup, gateway call or channel-row read starts, and no count starts after it.

DMs are left out on purpose (non-goals). Nothing in an answer says why a channel is missing.

### 6.4 READY (`RpcService`, the session RPC)

Only when the request has `unread_counts_capable`, the user is not a bot, and
`feature_unread_counts` is not 0 for the user (§5.1). `UnreadCountService.countForSession`
takes the read states, the session's guild ids, the guild settings already loaded and
`nsfwAllowed`:

1. Take the read states already loaded. Drop, before anything is read, the rows that can never
   be counted and that the row itself tells: a thread's row, and a row stamped with a community
   the session is not in (one the user left).
2. Read `channel_state` for the remaining channels in batches (`getChannelStates`). Keep the
   rows whose channel has a `last_message_id` newer than the row's marker.
3. Drop the rows the user's guild settings mute, as far as the settings already loaded say
   so: the guild is muted, or the channel's override is muted, and the mute has not expired.
   The client never shows those (§7.5); if it disagrees it asks through the route.
4. Order the rest by newest channel activity and walk them, a window at a time, keeping the
   first `UNREAD_COUNT_MAX_CHANNELS` that **can be counted**: a row stamped with its community
   needs no lookup; any other row's channel meta is loaded (the in-process cache), and a DM or
   group DM, a category, a thread, a channel of a community the user left or of a muted
   community, or a channel whose meta fails is dropped here. **So a non-countable row never
   takes one of the 100 slots.**
5. Authorise the chosen rows (§6.3, with the session's guild ids and `nsfwAllowed`) and count
   them (§6.2), `UNREAD_COUNT_CONCURRENCY` at a time.
6. Put `unread_count` and `unread_through` on the mapped rows.

The whole step is one timed step (`count_unread`) raced against
`UNREAD_COUNT_READY_BUDGET_MS`; at the budget the abort signal fires (§6.3) and READY goes out
with the counts finished so far, or none. On any error the same. **Counting never fails or
delays a session start beyond the budget.** A session without the flag, a bot, or a user with
the feature off runs none of it.

### 6.5 Cost

| When | Extra work |
|---|---|
| A message is sent, edited or deleted | none |
| An acknowledgement | none |
| READY, session without the flag | none |
| READY, with the flag | one batched `channel_state` read per 100 read states; the channel meta of unread rows not stamped with their community (in-process cache); one "viewable channels" call to the gateway per community with an unread row; **one permissions call to the gateway per viewable unread channel** (at most 100, answered from the gateway's memory); **one community read from the gateway per community** where a channel lacks Read Message History or the user may not open age-restricted channels; **for such an age-gated user, one or two multi-key reads of channel rows**; per counted channel (at most 100): one bucket-list read and usually one key-only range read of at most 100 message ids (none when the bucket list is cut) |
| `POST /read-states/unread-counts` | the same per channel, for at most 100 channels, within 2 s |
| Feature off (`feature_unread_counts` 0) | none; the route is a 404 |

The size of a community does not appear in any line. No time was measured (§14).

### 6.6 What the server does not do

- No count in `MESSAGE_ACK` (finding 4).
- No count for a row whose channel is read: the client knows it is zero.
- No cache. A repeated READY repeats the reads; they are bounded. A cache keyed by
  `(channel, marker, last_message_id)` is the first optimisation if a measurement asks for one.

## 7. The client design

### 7.1 State (`flaxative-core::unread_counts`, new, per account)

```rust
pub struct UnreadCounts {
    by_channel: HashMap<Snowflake, Entry>,
    in_flight: Option<Flight>,      // the channels of the one request under way
    // the planner's bookkeeping: earliest next request, retry step
}

struct Entry {
    count: u32,                     // 0..=100; 100 means "100 or more"
    marker: Option<Snowflake>,      // the read marker the count belongs to
    through: Option<Snowflake>,     // the horizon
    exact: bool,                    // false once a capped count lost a message
}
```

What a channel's count is (`unread_count(app, channel) -> ChannelUnread`):

| Case | Answer |
|---|---|
| The channel is not unread (`has_unread_messages` is false) | `Read` |
| An entry exists, its `marker` equals the channel's current read marker, and the channel's `last_message_id` is not newer than `through` | `Known(count)` |
| Anything else | `Unknown` |

So a count is never trusted for another marker than the one it was made for, and never when
the channel holds a message the count does not cover.

### 7.2 Where counts come from

**READY** (capability on): every row with `unread_count` becomes an entry
(`marker = last_message_id`, `through = unread_through`). Entries of the previous session are
dropped.

**Live `MESSAGE_CREATE`** in a known community channel, from someone else:
- The channel was `Read` before the message: a new entry, count 1, `through` = the message.
- It was `Known(n)` and the message is newer than `through`: `min(n + 1, 100)`,
  `through` = the message.
- The message is not newer than `through`: nothing (the count holds it already).
- It was `Unknown`: it stays unknown; the message's id is remembered if a request for the
  channel is under way (below).

This works on the gateway's order alone and needs no author rule beyond "not mine".

**`MESSAGE_DELETE` and `MESSAGE_DELETE_BULK`**, for each id newer than the marker and not
newer than `through`:
- `Known(n)` with `n < 100`: `n - 1`. If that was the last one, the entry says 0 (the
  channel may still be "unread" by its `last_message_id`; the rail then shows the plain pill,
  §8.3).
- `Known(100)`: the count is no longer exact; the entry is dropped and asked for again.

**The route's answer**, per entry: used only if its `last_message_id` equals the channel's
current marker. Then `count` = the answer plus the live messages remembered during the
request that are newer than the answer's `unread_through`, capped at 100. A delete seen
during the request drops the answer; the channel is asked for again.

### 7.3 Acknowledgements

- **Reading here** (`ack_newest`, `bulk_ack`): the marker moves to the newest message, so the
  channel is `Read`. Its entry is dropped. No request.
- **`MESSAGE_ACK` from another device**: the marker moves. If the channel is now read, it is
  `Read`. If not (a "Mark as unread" elsewhere), the old entry no longer matches the marker:
  `Unknown`, asked for through the route.
- **"Mark as unread" here** (`start_manual_ack`): the marker moves back; `Unknown`. The
  request for the new count is planned only after the ack request has been answered, so the
  server counts from the new marker; the answer's `last_message_id` check (§7.2) covers the
  rest.
- **The user's own message**: moves the marker (as today), so the channel is `Read`.

### 7.4 Asking (the planner)

After an event that can change the answer (READY, a message event, an acknowledgement, a
passive update, a notification-settings change, a channel or permission change, a timer):

1. The wanted set: for every community of the account, the channels of `channel_tree` that
   are `unread` (so viewable and not muted) and `Unknown`, and not in the request under way.
2. If the capability is off, the account is not connected, or the set is empty: nothing.
3. One request at a time per account, at most 100 channels (unread channels of the selected
   community first, then by newest activity), at least 2 s after the previous one started.
   The wait is an `Effects::schedule` timer; the core has no clock.
4. A failure: retry after 5 s, then 30 s, then stop until the next READY or the next event
   that changes the wanted set. A 429 waits what the server says. A 404 or 405 stops asking
   for the session (a server that advertises the feature but lacks the route).
5. A channel the answer leaves out (not viewable, by the server's account) is remembered as
   refused until the next READY or a permission change, and not asked for again.

`PASSIVE_UPDATES` (finding 6) raises a channel's `last_message_id` past `through`, so the
channel turns `Unknown` and is asked for again, at most once per 30 s per channel.

### 7.5 The community's number (`guild_unread_count(app, guild) -> Option<u32>`)

Over the channels of `channel_tree(app, guild)` that are `unread` (exactly the pill's set):

- the capability is off: `None`;
- any of them is `Unknown`: `None`;
- else the sum of the `Known` counts; `None` if it is 0.

`None` draws today's pill. A partial sum is never shown: a number that later goes *down*
without anything being read would be a lie.

Muted channels, muted categories and muted communities are not in the set, because `unread`
excludes them (`read_state.rs:402-404`). Their mentions still count in the red badge.

### 7.6 Protocol and transport

- `fluxer-proto`: `ReadState` gains `unread_count: Option<u32>` and
  `unread_through: Option<Snowflake>`, both lenient (a value that is not a non-negative
  integer or not an id reads as absent; a count over 100 reads as 100).
  `IDENTIFY_FLAGS` gains `1 << 30`. `GATEWAY_FEATURE_UNREAD_COUNTS`,
  `ReadyPayload::unread_counts()`, `WellKnown::unread_counts()`. `UnreadCountsRequest`,
  `UnreadCountsResponse`.
- `fluxer-api`: `unread_counts(channel_ids)`.
- `flaxative-core`: `Session::unread_counts` (+ `unread_counts_advertised`, reported only),
  `ApiRequest::UnreadCounts`, `ApiResult::UnreadCounts`, `ApiRequest::is_unread_counts()`.
- `apps/flaxative`: the runtime arm for the request.
- `fluxer-devserver`: the capability, counts in READY, the route, scenarios (§10).

## 8. The pill

### 8.1 The tab **[our call]**

When a community has a number (§7.5) and is not selected, the 8 px pill is replaced by a
**count tab**: the same white shape on the same edge, grown to hold digits.

| | Value |
|---|---|
| Position | flush with the rail's left edge, centred on the slot's height (as the pill) |
| Height | 16 px |
| Width | the text plus 4 px on the left and 5 px on the right; at least 16 px |
| Shape | square on the left, fully rounded on the right (radius 8 px) |
| Fill | `text_primary` (the pill's colour) |
| Text | `FONT_SANS_SEMIBOLD`, 10 px, line height 10 px, in `background_secondary` (the rail's colour) |
| Ring | 2 px of `background_secondary` above, below and to the right, so it reads over an icon |
| Text | "1" to "99"; "99+" from 100 |

- The icon starts 14 px from the edge. "5" (about 16 px) touches it; "42" (about 21 px) and
  "99+" (about 27 px) overlap its left edge by about 7 and 13 px *(estimates; the golden
  decides)*, behind the ring, the way the mention and voice badges overlap its corners.
- Both themes use the same two tokens, so the tab is dark on light in Light.
- Nothing animates. The tab is not a button; a click goes to the icon as today.

### 8.2 With mentions

Both are drawn: the red badge at the icon's lower right with the mentions, the white tab on
the left edge with all unread messages. They never touch (opposite sides).

### 8.3 When the pill stays

| State | Left edge |
|---|---|
| Selected community | the 40 px bar, as today (no tab; §15 D7) |
| Unread, number known and at least 1 | the tab |
| Unread, number unknown, or 0 (the newest message was deleted), or the server has no counts | the 8 px pill, as today |
| Not unread, or muted | nothing |

### 8.4 Elsewhere in the rail

- The DM button and the unread DMs under it: unchanged (plain pill, red badge).
- A collapsed account group's DM button: the plain pill, never a number. The rail has no
  folders, so there is no folder rule.
- Every account's group draws its own communities by its own server's capability.
- An unavailable community (dimmed icon) draws the tab like the pill, undimmed.
- The tooltip is unchanged.

## 9. Privacy and safety

- **No count for a channel the user may not view** (§6.3), on both paths. An answer never
  says whether a channel exists.
- The count reveals nothing the messages do not: a user who may view the channel can list
  them.
- The route reads at most 100 channels of at most 100 rows and is rate limited. READY's work
  is bounded by a count and by a time budget.
- **Server data never panics the client**: bad `unread_count` or `unread_through` values read
  as absent; counts are clamped to 100 and added with saturation; an answer naming a channel
  that was not asked for is ignored.
- No message content, author or channel name is logged by this work. Channel ids and counts
  may be logged at debug level as today's read-state logs do.

## 10. Testing

Everything runs offline. No test contacts `fluxer.forked.io` or any real server.

| Where | What |
|---|---|
| Fork API (vitest, `createApiTestHarness`) | the count at 0, 1, 99, 100, 150 messages, across buckets, after a delete, with no read state; the planner test; authorisation (not a member, not viewable, DM, thread, unknown id); the route's shape, limits and silence; READY with and without the flag, the budget, a failing count |
| Fork gateway (eunit) | `unread_counts` in `gateway_features`; the identify bit reaches the RPC request |
| `fluxer-proto` | lenient parsing; the fixtures; `IDENTIFY_FLAGS` |
| `fluxer-devserver` | counts in READY from its message store; the route; scenarios `unread_counts` (several communities: 3, 42, 150 unread, one muted, one with a mention, one whose count is left to the route), `unread_counts_upstream` (no capability), `unread_counts_passive` (a community that only sends passive updates), `unread_counts_flaky` (the route fails twice) |
| `flaxative-core` | the table of §7.1 as a property test (`count_and_pill_agree`); every rule of §7.2 to §7.4; the capability rule |
| `apps/flaxative` | the runtime arm against the devserver; `upstream_server_gets_zero_unread_count_requests` |
| `flaxative-ui` | the tab's text and sizes; the scenes of §11 |

## 11. Screenshot scenes

New goldens in `crates/flaxative-ui/tests/screenshots.rs`, registered in `screenshot_suite.rs`
(an `UNREAD_COUNT_SCREENS` list), with a row each in `docs/screenshots/README.md`, drawn in
the `fluxer-native-shots:u2204` container (lavapipe) by the main session:

| Golden | Shows |
|---|---|
| `rail_unread_counts` | a rail with: a read community; "3"; "42"; "99+"; "7" with a mention badge "2"; an unread community whose count is unknown (plain pill); the selected community (tall bar); a muted community (nothing); `light_` twin |
| `rail_unread_counts_voice` | "12" on a community that also has the voice badge and a mention badge (all three at once) |
| `rail_unread_counts_accounts` | two account groups: one with tabs, one on a server without counts (plain pills); a third, collapsed, with its DM button's plain pill |

No existing golden changes: without the capability the rail draws byte for byte what it
draws today, and no existing scene sets it.

## 12. Parity

- `docs/parity/dailyuse.md`, a new row under the guild pill's row (line 223): "Guild pill |
  Unread message count in place of the pill | done | **Flaxative and fork addition, not in
  upstream**: needs `unread_counts` in READY's `gateway_features`; without it the pill".
- `docs/parity/README.md`: the sentence on `dailyuse.md` gains "and the fork addition
  'unread counts'".
- `docs/parity/settings.toml`: no entry (no setting).
- The fork's `SYNC-NOTES.md`: the identify bit, the two read-state keys, the route, the
  capability, to re-check at every upstream sync.

## 13. Deviations from the original (deliberate)

- The number itself (§3.3).
- The client sends identify bit 30, which the original does not know.
- On a server with counts, the rail's left edge can show a 16 px tab where the original shows
  an 8 px pill.

## 14. Risks and what could not be verified

- **No timing was measured.** The cost table (§6.5) is counted in reads, not milliseconds.
  The READY budget (1.5 s), the route's deadline (2 s) and the caps bound the worst case. The
  `count_unread` step is in READY's `_timings` (staff accounts only, shown by no client), not
  in a log line; the first deploy looks at the `Unread count: …` log lines the fork's deploy
  notes list (§16.1). If it is too slow: the cache of §6.6, then alternative B (§4).
- **The Postgres KV planner** was read, not run, for the statements of §6.2 and for a batched
  `channel_state` read by several keys. The plan test pins it; if the batched read is not
  planned, point reads with a concurrency of 16 replace it.
- **`getViewableChannels`** was read on the API side only. Which channel types its answer
  holds (voice channels' text, announcement channels) is checked by the service's tests
  against the fake gateway and by Charles's acceptance on the real one *(unverified)*.
- **A call back to the gateway during session start** (§6.3 from §6.4) is new. Each call has
  a timeout and READY has a budget, so the worst case is a READY without counts; the route
  then fills them.
- **Bit 30 on upstream gateways**: the fork's gateway ignores unknown identify bits, and that
  code is upstream's. Other servers' versions were not read *(unverified)*.
- **The shard-drain path** of the gateway keeps a session's READY data; whether it can replay
  a stored READY with stale counts was not followed. The client's horizon check (§7.1) turns
  a stale count into `Unknown` when the channel moved, which bounds the damage.
- **The tab's widths** are estimates until the golden is drawn.
- **Other feature branches of the fork** (game icons, personal name banners, flag banners,
  community tags) also append to `gateway_features()` and to discovery; the merge keeps both
  sides.
- **Between the count and READY's channel list** a message can arrive. The horizon check
  catches it: the channel is `Unknown` and asked for once.

## 15. Decisions

Charles's two decisions are in §0. The rest are **[our call]**; each line gives the
recommended answer first, then the alternative Charles may choose.

- **D1 — Whose messages count: everybody's after your read marker.** In practice that is
  "others only", because sending marks the channel read for you. Only after "Mark as unread"
  do your own later messages count, as they sit under the new-messages line.
  *Alternative:* skip your own always; the server would read authors and the client could no
  longer follow a delete by its id alone.
- **D2 — Blocked users' messages count.** They make the channel unread and show the pill
  today; a number that disagreed with the pill (a pill with "0") would be worse.
  *Alternative:* exclude them in both the pill and the number: a change to today's unread
  rule, its own piece of work.
- **D3 — Muted channels, categories and communities do not count**, exactly as they do not
  make the pill show. Mentions there still show the red badge.
- **D4 — Threads do not count**, because the pill does not see them. They join when the pill
  does.
- **D5 — Every kind of message counts** (system messages such as joins and pins, webhooks,
  bots): each makes the channel unread today.
- **D6 — Cap 100, shown "99+"**, also for the sum over channels.
- **D7 — The selected community shows its bar, not a number**, as it shows no pill today.
  *Alternative:* draw the tab over the bar for the other channels' unread messages.
- **D8 — Flaxative sends the identify bit to every server.** *Alternative:* only where
  discovery advertises the feature; that needs per-connection flags in `fluxer-gateway`.
- **D9 — Counts in READY *and* a small route.** READY carries what read states can carry
  **[Charles]**; the route covers the rest (finding 2, "Mark as unread", passive updates).
  *Alternative considered:* the route alone, with nothing in READY: less server code and no
  work at session start, but one request after every start, and not what Charles asked for.
- **D10 — No setting** to hide the number. *Alternative:* an Appearance switch; a follow-up
  if he wants one.
- **D11 — An unknown count shows the plain pill, never a partial sum** (§7.5).
- **D12 — DMs get no number** (their red badge is one already), and a collapsed account
  group's DM button keeps the plain pill.
- **D13 — No count in `MESSAGE_ACK`** (finding 4); the client works it out or asks.
- **D14 — Count on demand** (§4), with no cache at first.
- **D15 — The tab's look** (§8.1): 16 px high, white with the rail's colour for the digits, a
  2 px ring. *Alternative:* the mention badge's shape in white at the icon's lower left; it
  would read as a second badge, which Charles ruled out.

## 16. As built (2026-12-07)

Both halves are built and tested without the live instance. Charles's checklist is
`docs/acceptance/unread-counts.md`.

### 16.1 Server (fork `charles/fluxer`, branch `feat-unread-counts`, head `1c8aafef2`)

Cut from `main` at `92fbde20e` (the plan named `7cc3023b6`; `main` had moved). **Not merged,
not deployed**; the deploy notes are `.forgejo/DEPLOY-unread-counts.md` on that branch. What
changed from §5 and §6 as first written, after two rounds of review (`b291de8fc`,
`7dbb58c34`), is now in those sections:

- **Authorisation is the rule of reading messages** (§6.3): Read Message History per channel
  through the gateway's `getUserPermissions`, else the community's `message_history_cutoff` as a
  floor (only messages from it on are counted); the age gate for a user who may not open
  age-restricted channels (`nsfwAllowed`); every lookup and gateway call fails closed; the
  abort signal of READY's budget and of the route's deadline stops new work.
- **The count** (§6.2): `countMessagesAfter(channelId, after, cap, maxBuckets)`; a cut bucket
  list answers `{cap, last_message_id}` at once without reading a message; the message reads
  are key-only through an opt-in path of the Postgres KV executor that only these two reads
  take.
- **READY** (§6.4): threads, left communities, DMs, categories and muted rows are dropped
  before the newest 100 are chosen, so they take no slot.
- **The route** (§5.4): one 2 s deadline (`UNREAD_COUNT_REQUEST_BUDGET_MS`); 404 when the
  feature is off for the caller.
- **The off switch** (§5.1): the limit key `feature_unread_counts` (default 1), per user or for
  everyone; at 0 the session data lists `unread_counts` in `disabled_gateway_features`, READY
  runs no count, the route is a 404, and at 0 for everyone discovery says `false`.
- **The cost** (§6.5) gained the permissions calls, the community reads and, for age-gated
  users, the channel-row reads.
- **Timings** (§14): no log line carries the `count_unread` step; READY's `_timings` does (staff
  accounts only), and no client shows it. The deploy notes list the `Unread count: …` log lines
  to look for instead.

### 16.2 Client (`charles/fluxer-native`, branch `feat-unread-counts`, Tasks 7–15)

As §5 and §7 to §11 describe, with these differences and details:

- **The capability** (Task 10): `Session::unread_counts_live()` also needs the gateway to be
  live on the connection that granted it; `unread_counts_advertised` (discovery) is reported
  only.
- **The store** (Task 11) has no `exact` field: a delete at the cap drops the entry (it becomes
  `Unknown` and is asked for), which is the same answer. The store lives on
  `Session::unread_counts`, so a disconnect keeps the numbers (no flicker); requests are sent
  only while live. A `PASSIVE_UPDATES` during a request spoils that channel's answer, as a
  delete does (the property test `count_and_pill_agree` found it: messages the session was
  not sent are in neither the answer nor the live ones).
- **The planner** (Task 12): it runs last among the reducers, only after an event that can
  change its answer. A 429 waits the server's `retry_after` (at least the 2 s gap) and is not
  counted as a failure. A 404 or 405 stops it until the next READY (§5.1's off switch for a
  connected session lands here). A channel left out of an answer is not asked for again until
  the next READY or a channel, role or own-member change. **Three unusable answers** for the
  same marker (the answer's `last_message_id` is never the channel's marker) leave the
  channel `Unknown` for that marker, so a marker the server never agrees on is not asked
  every 2 s (`UNUSABLE_ANSWERS`).
- **The community's number** (§7.5) is capped at 100 as well as saturating.
- **The runtime** (Task 13): `fluxer-api` does not retry the route on a 429; the error carries
  the wait for the planner. The request is a plain read, not queued behind writes.
- **The rail** (Task 14): `left_edge(selected, unread, count)` is the rule of §8.3; `slot`
  takes a `LeftEdge`. Scenes `rail_unread_counts` (and `light_`), `rail_unread_counts_voice`,
  `rail_unread_counts_accounts`; no existing golden changed.
- **The devserver** (Task 9) keeps muted rows in READY (the fork drops them, §6.4), so the
  client's own muting rule is what the client tests exercise. Its refused channel
  (`refuse = ["staff-only"]`) is viewable as the client sees the community: the server's
  silence leaves that community on the plain pill (a partial sum is never shown, D11).
  Since Task 15 its `unread_through` is never below the channel's `last_message_id` of READY
  (a delete does not lower it, as the fork's `channel_state`); before, a deleted newest
  message left the channel unknown for ever after a restart.
- **Forum and media channels** (found by Task 15's acceptance run): their `last_message_id`
  is their newest post, a thread, which the server does not count in the channel; its answer
  is `0` with `unread_through: null`, so the channel stays `Unknown` and the planner asked
  for it every 2 s for as long as it stayed unread. Now an answer whose horizon stops short
  of the channel's newest message counts as unusable (`UNUSABLE_ANSWERS`): asked at most
  three times per marker, until the next READY or a channel, role or own-member change. A
  community with an unread forum or media channel therefore keeps the plain pill (D11). To
  decide (follow-up): leave thread-only channels out of the number as threads are (D4), so
  such a community shows the number of its other channels.
- **Acceptance** (Task 15): `apps/flaxative/tests/unread_counts_acceptance.rs`, the whole client
  against the devserver scenarios `unread_counts`, `unread_counts_upstream`,
  `unread_counts_passive`, `unread_counts_flaky` and the two-world `unread_counts_accounts`
  (new: `unread_counts` beside `unread_counts_upstream`, in place of the plan's `multi`). The
  flaky route's retries are real time (5 s, then 30 s), so that test takes about 40 s, as does
  the passive one (its 30 s refresh); every other wait is on a condition within 10 s.
