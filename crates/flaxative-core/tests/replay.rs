//! Replays a session recorded with the app's `--record` through the real parsers and the
//! store, to find where the wire models disagree with a real server.
//!
//! Skipped unless `FLUXER_REPLAY_DIR` names a directory holding `gateway.jsonl` and/or
//! `rest.jsonl`:
//!
//! ```text
//! FLUXER_REPLAY_DIR=/path/to/recording cargo test -p flaxative-core --test replay -- --nocapture
//! ```
//!
//! A recording is the owner's private data. This test never prints a value from it: a failure
//! is reported as the frame type or endpoint, the JSON key path (object keys that are ids are
//! written `<id>`) and the parse error with every quoted value removed; the store checks print
//! counts only. Never commit a recording or paste one into a fixture: build fixtures by hand
//! with the same structure and the fake identities of `fixtures/`.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use flaxative_core::selectors::members::{UNKNOWN_USER_NAME, display_name};
use flaxative_core::{ApiResult, App, CoreConfig, CoreEvent, LocalSettings, PersistResult};
use fluxer_proto::gateway::{
    Envelope, GatewayEvent, Hello, MemberListGroup, MemberListMember, Opcode, VoiceState,
};
use fluxer_proto::{
    AuthToken, CallEligibility, Channel, Guild, GuildMember, GuildReadyData, LoginResponse,
    Message, Presence, ReadState, Role, RtcRegion, Snowflake, SoundboardSound, SoundboardSoundList,
    UserPartial, UserPrivate, WellKnown,
};
use secrecy::SecretString;
use serde::de::DeserializeOwned;
use serde_json::Value;
use url::Url;
use uuid::Uuid;

const ENV: &str = "FLUXER_REPLAY_DIR";

#[test]
fn recorded_session_parses_and_fills_the_store() {
    let Some(dir) = std::env::var_os(ENV).map(PathBuf::from) else {
        eprintln!("{ENV} is not set: skipping the replay");
        return;
    };
    let mut report = Report::default();
    let rest = read_jsonl(&dir.join("rest.jsonl"));
    let gateway = read_jsonl(&dir.join("gateway.jsonl"));
    assert!(
        !rest.is_empty() || !gateway.is_empty(),
        "{ENV} holds neither rest.jsonl nor gateway.jsonl"
    );

    let mut well_known = None;
    let mut me = None;
    let mut pages = Vec::new();
    for (line, record) in rest.iter().enumerate() {
        check_rest(
            line + 1,
            record,
            &mut report,
            &mut well_known,
            &mut me,
            &mut pages,
        );
    }

    let mut events = Vec::new();
    for (line, record) in gateway.iter().enumerate() {
        if let Some(event) = check_gateway(line + 1, record, &mut report) {
            events.push(event);
        }
    }

    let store = replay_store(well_known, me, pages, events, &mut report);
    eprintln!("{}", report.summary);
    if let Some(store) = store {
        eprintln!("{store}");
    }
    assert!(
        report.failures.is_empty(),
        "{} mismatch(es) between the recording and the models:\n{}",
        report.failures.len(),
        report.failures.join("\n")
    );
}

#[derive(Default)]
struct Report {
    failures: Vec<String>,
    summary: String,
}

impl Report {
    fn fail(&mut self, what: &str, path: &str, error: &str) {
        self.failures.push(format!("  {what}: {path}: {error}"));
    }

    fn note(&mut self, line: &str) {
        let _ = writeln!(self.summary, "{line}");
    }
}

fn read_jsonl(path: &Path) -> Vec<Value> {
    let Ok(text) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    text.lines()
        .filter(|line| !line.trim().is_empty())
        .enumerate()
        .map(|(index, line)| {
            serde_json::from_str(line)
                .unwrap_or_else(|_| panic!("{}: line {} is not JSON", path.display(), index + 1))
        })
        .collect()
}

// ---------------------------------------------------------------------------------------------
// REST

/// The endpoints the client calls, by method and path with ids replaced by `{id}`.
fn rest_model(method: &str, path: &str) -> Option<&'static str> {
    let path = path
        .trim_start_matches("/api")
        .trim_start_matches("/v1")
        .split('?')
        .next()
        .unwrap_or_default();
    let shape: Vec<&str> = path
        .split('/')
        .map(|part| {
            if !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()) {
                "{id}"
            } else {
                part
            }
        })
        .collect();
    Some(match (method, shape.join("/").as_str()) {
        ("GET", "/.well-known/fluxer") => "WellKnown",
        ("GET", "/users/@me") => "UserPrivate",
        ("POST", "/auth/login") => "LoginResponse",
        ("POST", "/auth/login/mfa/totp") => "AuthToken",
        ("GET", "/channels/{id}/messages") => "Vec<Message>",
        ("POST", "/channels/{id}/messages") | ("PATCH", "/channels/{id}/messages/{id}") => {
            "Message"
        }
        ("GET", "/channels/{id}/call") => "CallEligibility",
        ("GET", "/channels/{id}/rtc-regions") => "Vec<RtcRegion>",
        ("GET", "/guilds/{id}/soundboard-sounds") => "SoundboardSoundList",
        (
            "POST" | "PATCH",
            "/guilds/{id}/soundboard-sounds" | "/guilds/{id}/soundboard-sounds/{id}",
        ) => "SoundboardSound",
        ("GET", "/soundboard-default-sounds") => "Vec<SoundboardSound>",
        _ => return None,
    })
}

fn check_rest(
    line: usize,
    record: &Value,
    report: &mut Report,
    well_known: &mut Option<WellKnown>,
    me: &mut Option<UserPrivate>,
    pages: &mut Vec<(Snowflake, Vec<Message>)>,
) {
    let method = record["method"].as_str().unwrap_or_default();
    let path = record["path"].as_str().unwrap_or_default();
    let status = record["status"].as_u64().unwrap_or_default();
    let body = &record["response"];
    let endpoint = format!("{method} {}", redact_path(path));
    if !(200..300).contains(&status) || body.is_null() {
        report.note(&format!(
            "rest #{line}: {endpoint} -> {status} (body not checked)"
        ));
        return;
    }
    let Some(model) = rest_model(method, path) else {
        report.note(&format!("rest #{line}: {endpoint}: no model, not checked"));
        return;
    };
    let what = format!("rest #{line} {endpoint} as {model}");
    let ok = match model {
        "WellKnown" => locate::<WellKnown>(body).map(|v| *well_known = Some(v)),
        "UserPrivate" => locate::<UserPrivate>(body).map(|v| *me = Some(v)),
        "LoginResponse" => locate::<LoginResponse>(body).map(drop),
        "AuthToken" => locate::<AuthToken>(body).map(drop),
        "Vec<Message>" => locate::<Vec<Message>>(body).map(|items| {
            if let Some(channel) = path
                .split('/')
                .find_map(|part| part.parse::<u64>().ok().map(Snowflake))
            {
                pages.push((channel, items));
            }
        }),
        "Message" => locate::<Message>(body).map(drop),
        "CallEligibility" => locate::<CallEligibility>(body).map(drop),
        "Vec<RtcRegion>" => locate::<Vec<RtcRegion>>(body).map(drop),
        "SoundboardSoundList" => locate::<SoundboardSoundList>(body).map(drop),
        "SoundboardSound" => locate::<SoundboardSound>(body).map(drop),
        "Vec<SoundboardSound>" => locate::<Vec<SoundboardSound>>(body).map(drop),
        _ => unreachable!("rest_model returned {model}"),
    };
    match ok {
        Ok(()) => report.note(&format!("rest #{line}: {endpoint}: ok")),
        Err((path, error)) => report.fail(&what, &path, &error),
    }
}

/// `path` with every all-digit segment written `{id}`.
fn redact_path(path: &str) -> String {
    path.split('?')
        .next()
        .unwrap_or_default()
        .split('/')
        .map(|part| {
            if !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()) {
                "{id}"
            } else {
                part
            }
        })
        .collect::<Vec<_>>()
        .join("/")
}

// ---------------------------------------------------------------------------------------------
// Gateway

fn check_gateway(line: usize, record: &Value, report: &mut Report) -> Option<GatewayEvent> {
    let dir = record["dir"].as_str().unwrap_or("?");
    let frame = &record["frame"];
    let envelope: Envelope = match locate(frame) {
        Ok(envelope) => envelope,
        Err((path, error)) => {
            report.fail(&format!("gateway #{line} ({dir}) frame"), &path, &error);
            return None;
        }
    };
    let label = match (&envelope.op, envelope.t.as_deref()) {
        (Opcode::Dispatch, Some(t)) => t.to_owned(),
        (op, _) => format!("op {}", u8::from(*op)),
    };
    let what = format!("gateway #{line} ({dir}) {label}");
    if dir != "recv" {
        report.note(&format!("{what}: ok"));
        return None;
    }
    let d = envelope.d.clone().unwrap_or(Value::Null);
    match envelope.op {
        Opcode::Hello => {
            match locate::<Hello>(&d) {
                Ok(_) => report.note(&format!("{what}: ok")),
                Err((path, error)) => report.fail(&what, &path, &error),
            }
            None
        }
        Opcode::Dispatch => {
            let t = envelope.t.as_deref().unwrap_or_default();
            let event = match GatewayEvent::from_dispatch(t, d.clone()) {
                Ok(event) => event,
                Err(_) => {
                    // Parse again with positions to name the key path.
                    let (path, error) = locate_dispatch(t, &d);
                    report.fail(&what, &path, &error);
                    return None;
                }
            };
            if let GatewayEvent::Unknown { .. } = event {
                report.note(&format!("{what}: not modelled (Unknown)"));
                return Some(event);
            }
            let before = report.failures.len();
            match t {
                "READY" => check_ready_lists(&what, &d, report),
                "GUILD_CREATE" | "GUILD_SYNC" => check_guild_lists(&what, "d", &d, report),
                "GUILD_MEMBER_LIST_UPDATE" => check_member_list_items(&what, &d, report),
                _ => {}
            }
            if report.failures.len() == before {
                report.note(&format!("{what}: ok"));
            }
            Some(event)
        }
        _ => {
            report.note(&format!("{what}: ok"));
            None
        }
    }
}

/// The rows of a member list are read leniently (an unreadable one stays an empty row), so
/// each group and member row is checked on its own here.
fn check_member_list_items(what: &str, d: &Value, report: &mut Report) {
    let ops = d["ops"].as_array().map_or(&[][..], Vec::as_slice);
    for (o, op) in ops.iter().enumerate() {
        let items = op["items"].as_array().map_or(&[][..], Vec::as_slice);
        for (i, item) in items.iter().enumerate() {
            let result = if let Some(group) = item.get("group") {
                locate::<MemberListGroup>(group).map(drop)
            } else if let Some(member) = item.get("member") {
                locate::<MemberListMember>(member).map(drop)
            } else {
                Err((String::new(), "neither group nor member".to_owned()))
            };
            if let Err((path, error)) = result {
                report.fail(what, &format!("d.ops[{o}].items[{i}]{path}"), &error);
            }
        }
    }
}

/// The lists of `READY` that are read leniently: an entry that does not parse is dropped
/// rather than failing the dispatch, so each entry is checked on its own here.
fn check_ready_lists(what: &str, d: &Value, report: &mut Report) {
    check_each::<UserPartial>(what, "d.users", &d["users"], report);
    check_each::<Channel>(what, "d.private_channels", &d["private_channels"], report);
    check_each::<ReadState>(what, "d.read_states", &d["read_states"], report);
    check_each::<Presence>(what, "d.presences", &d["presences"], report);
    check_each::<Snowflake>(what, "d.pinned_dms", &d["pinned_dms"], report);
    if let Some(guilds) = d["guilds"].as_array() {
        for (index, guild) in guilds.iter().enumerate() {
            check_guild_lists(what, &format!("d.guilds[{index}]"), guild, report);
        }
    }
}

fn check_guild_lists(what: &str, at: &str, guild: &Value, report: &mut Report) {
    if let Err((path, error)) = locate::<GuildReadyData>(guild) {
        report.fail(what, &join(at, &path), &error);
        return;
    }
    if !guild["properties"].is_null()
        && let Err((path, error)) = locate::<Guild>(&guild["properties"])
    {
        report.fail(what, &join(&format!("{at}.properties"), &path), &error);
    }
    check_each::<Channel>(what, &format!("{at}.channels"), &guild["channels"], report);
    check_each::<GuildMember>(what, &format!("{at}.members"), &guild["members"], report);
    check_each::<Role>(what, &format!("{at}.roles"), &guild["roles"], report);
    check_each::<Presence>(
        what,
        &format!("{at}.presences"),
        &guild["presences"],
        report,
    );
    check_each::<VoiceState>(
        what,
        &format!("{at}.voice_states"),
        &guild["voice_states"],
        report,
    );
}

fn check_each<T: DeserializeOwned>(what: &str, at: &str, list: &Value, report: &mut Report) {
    let Some(items) = list.as_array() else {
        return;
    };
    for (index, item) in items.iter().enumerate() {
        if let Err((path, error)) = locate::<T>(item) {
            report.fail(
                &format!("{what} (entry dropped)"),
                &join(&format!("{at}[{index}]"), &path),
                &error,
            );
        }
    }
}

fn join(prefix: &str, path: &str) -> String {
    path.strip_prefix('$').map_or_else(
        || format!("{prefix}.{path}"),
        |rest| format!("{prefix}{rest}"),
    )
}

// ---------------------------------------------------------------------------------------------
// The store

fn replay_store(
    well_known: Option<WellKnown>,
    me: Option<UserPrivate>,
    pages: Vec<(Snowflake, Vec<Message>)>,
    events: Vec<GatewayEvent>,
    report: &mut Report,
) -> Option<String> {
    let ready_user = events.iter().find_map(|event| match event {
        GatewayEvent::Ready(ready) => Some(ready.user.clone()),
        _ => None,
    });
    let (Some(well_known), Some(me)) = (well_known, me.or(ready_user)) else {
        report.note("store: no discovery answer or user in the recording; not replayed");
        return None;
    };
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://instance.invalid").expect("instance URL"),
    ));
    // A stored token: the session goes Discover -> Me -> LoggedIn.
    app.apply(CoreEvent::Persisted(PersistResult::Loaded {
        token: Some(SecretString::from("replay")),
        settings: LocalSettings::new(Uuid::nil(), String::new()),
        cached_ready: None,
    }));
    app.apply(CoreEvent::Api(ApiResult::Discover(well_known)));
    app.apply(CoreEvent::Api(ApiResult::Me(Box::new(me))));
    if app.session.user().is_none() {
        report.fail(
            "store",
            "$",
            "the session did not log in with the recorded answers",
        );
        return None;
    }

    let mut out = String::from("store after the replay:");
    let mut ready_seen = false;
    for event in events {
        let expected = match &event {
            GatewayEvent::Ready(ready) => Some(expectations(ready)),
            _ => None,
        };
        app.apply(CoreEvent::Gateway(event));
        if let Some(expected) = expected {
            ready_seen = true;
            check_after_ready(&app, &expected, report, &mut out);
        }
    }
    for (channel_id, items) in pages {
        app.apply(CoreEvent::Api(ApiResult::Messages {
            channel_id,
            before: None,
            items,
        }));
    }
    if !ready_seen {
        out.push_str("\n  no READY in the recording");
    }
    let _ = write!(
        out,
        "\n  final: {} guild(s), {} channel(s), {} user(s), {} presence(s)",
        app.guilds.by_id.len(),
        app.channels.by_id.len(),
        app.users.by_id.len(),
        app.presence.by_user.len(),
    );
    Some(out)
}

/// What a `READY` promises the store will hold, counted from the typed payload.
struct Expected {
    guilds: Vec<(Snowflake, usize)>,
    private_channels: Vec<Snowflake>,
    me: Snowflake,
}

fn expectations(ready: &fluxer_proto::ReadyPayload) -> Expected {
    Expected {
        guilds: ready
            .guilds
            .iter()
            .filter(|guild| guild.properties.is_some() && !guild.unavailable)
            .map(|guild| (guild.id, guild.channels.len()))
            .collect(),
        private_channels: ready.private_channels.iter().map(|c| c.id).collect(),
        me: ready.user.id,
    }
}

fn check_after_ready(app: &App, expected: &Expected, report: &mut Report, out: &mut String) {
    let _ = write!(
        out,
        "\n  after READY: {} guild(s) ({} in READY), {} private channel(s) ({} in READY), \
         {} user(s) known",
        app.guilds.by_id.len(),
        expected.guilds.len(),
        expected
            .private_channels
            .iter()
            .filter(|id| app.channels.by_id.contains_key(id))
            .count(),
        expected.private_channels.len(),
        app.users.by_id.len(),
    );
    for (index, (guild_id, channels)) in expected.guilds.iter().enumerate() {
        let Some(record) = app.guilds.by_id.get(guild_id) else {
            report.fail(
                "store after READY",
                &format!("guilds[{index}]"),
                "guild missing",
            );
            continue;
        };
        let stored = record
            .channels
            .iter()
            .filter(|id| app.channels.by_id.contains_key(id))
            .count();
        let named = record
            .members
            .keys()
            .filter(|user| display_name(app, **user, Some(*guild_id)) != UNKNOWN_USER_NAME)
            .count();
        let _ = write!(
            out,
            "\n    guild[{index}]: {stored}/{channels} channel(s), {} member(s), {named} named",
            record.members.len()
        );
        if stored != *channels {
            report.fail(
                "store after READY",
                &format!("guilds[{index}].channels"),
                &format!("{stored} of {channels} channels stored"),
            );
        }
        if named != record.members.len() {
            report.fail(
                "store after READY",
                &format!("guilds[{index}].members"),
                &format!(
                    "{} of {} members have no name",
                    record.members.len() - named,
                    record.members.len()
                ),
            );
        }
    }
    let missing_dms = expected
        .private_channels
        .iter()
        .filter(|id| !app.channels.by_id.contains_key(id))
        .count();
    if missing_dms > 0 {
        report.fail(
            "store after READY",
            "private_channels",
            &format!("{missing_dms} private channel(s) missing"),
        );
    }
    if display_name(app, expected.me, None) == UNKNOWN_USER_NAME {
        report.fail(
            "store after READY",
            "user",
            "the logged-in user has no name",
        );
    } else {
        out.push_str("\n    logged-in user: named");
    }
}

// ---------------------------------------------------------------------------------------------
// Locating a parse error without printing values

/// Parses `value` as `T`; on failure returns the key path of the error and the error with its
/// values removed.
fn locate<T: DeserializeOwned>(value: &Value) -> Result<T, (String, String)> {
    let (text, paths) = lines(value, None);
    serde_json::from_str(&text).map_err(|error| describe(&error, &paths))
}

/// Locates the error of a typed dispatch by parsing `{"t": t, "d": d}` with `t` first, so
/// `d` is read straight from the text and the error keeps its position.
fn locate_dispatch(t: &str, d: &Value) -> (String, String) {
    let (text, paths) = lines(d, Some(t));
    match serde_json::from_str::<GatewayEvent>(&text) {
        Ok(_) => (
            "d".to_owned(),
            "fails in from_dispatch but not here".to_owned(),
        ),
        Err(error) => describe(&error, &paths),
    }
}

fn describe(error: &serde_json::Error, paths: &[String]) -> (String, String) {
    let path = error
        .line()
        .checked_sub(1)
        .and_then(|line| paths.get(line))
        .cloned()
        .unwrap_or_else(|| "$".to_owned());
    (path, redact(&error.to_string()))
}

/// The error message without its position and without anything quoted, except the field name
/// of a missing or duplicate field.
fn redact(message: &str) -> String {
    let message = message
        .rsplit_once(" at line ")
        .map_or(message, |(head, _)| head);
    let keep_backticks =
        message.starts_with("missing field") || message.starts_with("duplicate field");
    let mut out = String::new();
    let mut quote: Option<char> = None;
    for c in message.chars() {
        match quote {
            Some(open) if c == open => {
                out.push(c);
                quote = None;
            }
            Some('`') if keep_backticks => out.push(c),
            Some(_) => {}
            None => {
                out.push(c);
                if c == '"' || c == '`' {
                    quote = Some(c);
                    if c == '"' || !keep_backticks {
                        out.push('…');
                    }
                }
            }
        }
    }
    out
}

/// Writes `value` as JSON with one token per line and returns the text together with the
/// key path of each line, so a `serde_json` error position maps to a path. With `tag`, the
/// value is wrapped as `{"t": tag, "d": value}`.
fn lines(value: &Value, tag: Option<&str>) -> (String, Vec<String>) {
    let mut out: Vec<(String, String)> = Vec::new();
    match tag {
        Some(tag) => {
            out.push(("{".to_owned(), "$".to_owned()));
            out.push((
                format!("\"t\": {},", Value::String(tag.to_owned())),
                "t".to_owned(),
            ));
            emit(value, "d", "\"d\": ", "", &mut out);
            out.push(("}".to_owned(), "$".to_owned()));
        }
        None => emit(value, "$", "", "", &mut out),
    }
    let text = out
        .iter()
        .map(|(line, _)| line.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    (text, out.into_iter().map(|(_, path)| path).collect())
}

fn emit(value: &Value, path: &str, prefix: &str, suffix: &str, out: &mut Vec<(String, String)>) {
    match value {
        Value::Object(map) => {
            out.push((format!("{prefix}{{"), path.to_owned()));
            let last = map.len().saturating_sub(1);
            for (index, (key, child)) in map.iter().enumerate() {
                let shown = if !key.is_empty() && key.bytes().all(|b| b.is_ascii_digit()) {
                    "<id>"
                } else {
                    key.as_str()
                };
                let child_path = if path == "$" {
                    shown.to_owned()
                } else {
                    format!("{path}.{shown}")
                };
                let key_prefix = format!("{}: ", Value::String(key.clone()));
                emit(
                    child,
                    &child_path,
                    &key_prefix,
                    if index == last { "" } else { "," },
                    out,
                );
            }
            out.push((format!("}}{suffix}"), path.to_owned()));
        }
        Value::Array(items) => {
            out.push((format!("{prefix}["), path.to_owned()));
            let last = items.len().saturating_sub(1);
            for (index, child) in items.iter().enumerate() {
                emit(
                    child,
                    &format!("{path}[{index}]"),
                    "",
                    if index == last { "" } else { "," },
                    out,
                );
            }
            out.push((format!("]{suffix}"), path.to_owned()));
        }
        scalar => out.push((format!("{prefix}{scalar}{suffix}"), path.to_owned())),
    }
}

#[test]
fn locate_reports_paths_without_values() {
    let value = serde_json::json!({
        "guilds": [{"members": [{"user": {"id": "1"}, "nick": "secret-nick"}]}],
        "123456": {"name": 5},
    });
    #[derive(serde::Deserialize, Debug)]
    #[expect(dead_code, reason = "only parsed")]
    struct User {
        id: String,
        username: String,
    }
    #[derive(serde::Deserialize, Debug)]
    #[expect(dead_code, reason = "only parsed")]
    struct Member {
        user: User,
    }
    #[derive(serde::Deserialize, Debug)]
    #[expect(dead_code, reason = "only parsed")]
    struct Guild {
        members: Vec<Member>,
    }
    #[derive(serde::Deserialize, Debug)]
    #[expect(dead_code, reason = "only parsed")]
    struct Top {
        guilds: Vec<Guild>,
    }
    let (path, error) = locate::<Top>(&value).expect_err("username is missing");
    assert_eq!(path, "guilds[0].members[0].user");
    assert_eq!(error, "missing field `username`");

    #[derive(serde::Deserialize, Debug)]
    #[expect(dead_code, reason = "only parsed")]
    struct Named {
        name: String,
    }
    let (path, error) = locate::<std::collections::HashMap<String, Named>>(
        &serde_json::json!({"123456": {"name": "fine"}, "999": {"name": "a-secret-value-of-the-wrong-type-is-fine-but-this-is-a-string"}, "7": {"name": 5}}),
    )
    .expect_err("a number is not a string");
    assert_eq!(path, "<id>.name");
    assert!(!error.contains('5'), "{error}");
    assert!(
        redact("invalid type: string \"secret\", expected u64 at line 3 column 4")
            == "invalid type: string \"…\", expected u64"
    );
    assert_eq!(
        redact("unknown variant `secret`, expected one of `a`"),
        "unknown variant `…`, expected one of `…`"
    );
}
