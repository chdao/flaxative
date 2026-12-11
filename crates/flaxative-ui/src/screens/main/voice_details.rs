//! The connection details popout the status line of the voice panel opens
//! (`fork:fluxer_app/src/features/voice/components/voice_connection_status/{VoiceDetailsPopout.tsx,shared.ts,EndpointCopyBadge.tsx}`
//! and the `.popout*` and `.chart*` rules of `VoiceConnectionStatus.module.css`).
//!
//! It shows the ping graph (the last 30 round trips), then the "Session" section: this
//! device's connection id, current and average ping, how long the call has lasted, how many
//! are in the channel and the endpoint (a click copies it). The original's "Advanced"
//! section (bandwidth, packet loss, transports) needs statistics the room does not report
//! yet and is left out.
//!
//! [`model`] is the testable half; [`view`] draws it.

use std::fmt::Write as _;

use flaxative_core::App;
use flaxative_core::selectors::voice_channel_user_count;
use flaxative_core::voice::VoiceConnection;
use flaxative_i18n::{msg, t};
use iced::widget::text::Wrapping;
use iced::widget::{
    Column, Stack, button, column, container, mouse_area, row, space, stack, svg, text,
};
use iced::{Center, ContentFit, Fill, Padding, Pixels, border};
use url::Url;

use super::voice_panel::{Message, millis, paint};
use crate::Element;
use crate::theme::fonts::{FONT_SANS_BOLD, FONT_SANS_SEMIBOLD};
use crate::theme::icons::{self, IconName};
use crate::theme::{DARK, Theme};

/// The popout's title.
pub const TITLE: &str = msg!("Voice connection");
/// The ping before the room measured one (`MEASURING_DESCRIPTOR`).
pub const MEASURING: &str = msg!("Measuring…");
/// How many round trips the graph shows (`latencyHistory.slice(-30)`).
pub const GRAPH_SAMPLES: usize = 30;

/// `.popoutContainer { padding: var(--spacing-3); gap: var(--spacing-3) }`.
const PADDING: f32 = 12.0;
const GAP: f32 = 12.0;
/// `.popoutContainer { border-radius: 0.5rem }`.
const RADIUS: f32 = 8.0;
/// `.popoutTitle { font-weight: 600; font-size: 0.875rem }`.
const TITLE_SIZE: f32 = 14.0;
/// `.popoutCloseButton { height: 1.5rem; width: 1.5rem }` with a 1rem `.iconSmall`.
const CLOSE_BUTTON: f32 = 24.0;
const CLOSE_GLYPH: f32 = 16.0;
/// `.popoutStatsSectionTitle { font-weight: 700; font-size: 0.6875rem; line-height: 0.875rem }`.
const SECTION_TITLE_SIZE: f32 = 11.0;
const SECTION_TITLE_LINE_HEIGHT: f32 = 14.0;
/// `.popoutStatsSection { gap: var(--spacing-2) }`, `.popoutStatsSectionRows { gap: var(--spacing-1) }`.
const SECTION_GAP: f32 = 8.0;
const ROWS_GAP: f32 = 4.0;
/// `.popoutStatLabel`, `.popoutStatValue { font-size: 0.75rem }`.
const STAT_SIZE: f32 = 12.0;
const STAT_LINE_HEIGHT: f32 = 16.0;
/// `.lockIcon { height: 0.75rem; width: 0.75rem }`.
const LOCK_GLYPH: f32 = 12.0;

/// The chart: `chartWidth = 300`, `chartHeight = 120`,
/// `padding = {top: 10, right: 10, bottom: 20, left: 40}`. The left 40 units, where the
/// labels are, are drawn as text next to the plot.
const CHART_WIDTH: f32 = 300.0;
const CHART_HEIGHT: f32 = 120.0;
const CHART_TOP: f32 = 10.0;
const CHART_RIGHT: f32 = 10.0;
const CHART_BOTTOM: f32 = 20.0;
const CHART_LEFT: f32 = 40.0;
/// `.gridText { font-size: 0.625rem }`, right-aligned 5 units left of the plot.
const GRID_TEXT_SIZE: f32 = 10.0;
const GRID_TEXT_LINE_HEIGHT: f32 = 12.0;

/// What the popout shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DetailsModel {
    /// This device's connection id ("Device:").
    pub connection_id: Option<String>,
    /// The device row shows a phone rather than a desktop.
    pub is_mobile: bool,
    /// "Current ping:": "12 ms", or [`MEASURING`].
    pub current_ping: String,
    /// "Average ping:", over the round trips the room reported; `None` before the first.
    pub average_ping: Option<String>,
    /// "Duration:", "m:ss" or "h:mm:ss", since the room was joined; `None` while it is
    /// being joined, and without the window's clock.
    pub duration: Option<String>,
    /// "Participants:": the connections in the channel, this one included.
    pub participants: usize,
    /// "Endpoint:", host and port only, for the whole call (#122).
    pub endpoint: String,
    /// The last [`GRAPH_SAMPLES`] round trips in ms, oldest first.
    pub graph: Vec<u32>,
}

/// The details of the connection in `app`; `None` while there is no room to describe
/// (outside voice, before the server answered, after a failure). `now_unix_ms` is the
/// window's clock, for the duration.
#[must_use]
pub fn model(app: &App, now_unix_ms: Option<i64>) -> Option<DetailsModel> {
    let connection = &app.voice.connection;
    let (endpoint, since) = match connection {
        VoiceConnection::Connecting { endpoint, .. } => (endpoint.as_str(), None),
        VoiceConnection::Connected {
            endpoint, since, ..
        }
        | VoiceConnection::Reconnecting {
            endpoint, since, ..
        } => (endpoint.as_str(), Some(*since)),
        VoiceConnection::Idle
        | VoiceConnection::AwaitingServer { .. }
        | VoiceConnection::Failed { .. } => return None,
    };
    let target = connection.target()?;
    let history: Vec<u32> = app.voice.live.rtt_history().map(millis).collect();
    let current = app.voice.live.rtt().map(millis);
    let average = (!history.is_empty()).then(|| {
        let sum: u64 = history.iter().copied().map(u64::from).sum();
        let count = history.len() as u64;
        // `Math.round(total / count)`.
        (sum * 2 + count) / (count * 2)
    });
    let duration = since
        .zip(now_unix_ms)
        .map(|(since, now)| format_duration((now - since.unix_millis()).max(0) / 1000));
    Some(DetailsModel {
        connection_id: connection.connection_id().map(str::to_owned),
        is_mobile: app.voice.own_state().is_some_and(|state| state.is_mobile),
        current_ping: current.map_or_else(|| t(MEASURING).to_owned(), format_millis),
        average_ping: average.map(|ms| format!("{ms} ms")),
        duration,
        participants: voice_channel_user_count(app, target.channel_id),
        endpoint: strip_endpoint(endpoint),
        graph: history[history.len().saturating_sub(GRAPH_SAMPLES)..].to_vec(),
    })
}

/// "12 ms" (`formatMilliseconds`).
#[must_use]
pub fn format_millis(ms: u32) -> String {
    format!("{ms} ms")
}

/// "m:ss", or "h:mm:ss" from an hour on (`formatDuration`); a negative count is "0:00".
#[must_use]
pub fn format_duration(seconds: i64) -> String {
    let seconds = seconds.max(0);
    let (hours, minutes, secs) = (seconds / 3600, seconds % 3600 / 60, seconds % 60);
    if hours > 0 {
        format!("{hours}:{minutes:02}:{secs:02}")
    } else {
        format!("{minutes}:{secs:02}")
    }
}

/// The endpoint as the popout shows it: host, and the port if the URL names one. What does
/// not parse is shown as it is.
#[must_use]
pub fn strip_endpoint(endpoint: &str) -> String {
    Url::parse(endpoint)
        .ok()
        .and_then(|url| {
            let host = url.host_str()?.to_owned();
            Some(match url.port() {
                Some(port) => format!("{host}:{port}"),
                None => host,
            })
        })
        .unwrap_or_else(|| endpoint.to_owned())
}

/// The highest value of the graph's scale: the highest sample plus 10.
fn scale_max(samples: &[u32]) -> f32 {
    #[expect(
        clippy::cast_precision_loss,
        reason = "round trips are far below 2^24 ms"
    )]
    let max = samples.iter().copied().max().unwrap_or(0) as f32;
    max + 10.0
}

/// The five values of the horizontal grid lines: 0, a quarter of the scale, …, the scale.
#[must_use]
pub fn grid_values(samples: &[u32]) -> [u32; 5] {
    let max = scale_max(samples);
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "small positive values"
    )]
    std::array::from_fn(|i| ((max / 4.0) * i as f32).round() as u32)
}

/// Where a value sits vertically in the chart, in chart units from the top.
fn y_of(value: f32, max: f32) -> f32 {
    let height = CHART_HEIGHT - CHART_TOP - CHART_BOTTOM;
    CHART_TOP + height - (value / max) * height
}

/// The plot as SVG: grid lines, axes, the line through the samples and a dot on each. Its
/// view box starts at the left edge of the plot (the labels are text beside it).
#[must_use]
pub fn graph_svg(samples: &[u32]) -> String {
    let theme = crate::theme::view_theme();
    let colors = theme.colors();
    let grid = colors.background_modifier_hover;
    let green = colors.status_online;
    let max = scale_max(samples);
    let width = CHART_WIDTH - CHART_LEFT;
    let plot = width - CHART_RIGHT;
    let mut out =
        format!(r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {width} {CHART_HEIGHT}">"#);
    // `.gridLine.gridLineHorizontal { opacity: 0.3 }`.
    for value in grid_values(samples) {
        #[expect(clippy::cast_precision_loss, reason = "small values")]
        let y = y_of(value as f32, max);
        let _ = write!(
            out,
            r#"<line x1="0" y1="{y}" x2="{plot}" y2="{y}" stroke-width="1" opacity="0.3" {}/>"#,
            paint("stroke", grid)
        );
    }
    let bottom = CHART_HEIGHT - CHART_BOTTOM;
    let _ = write!(
        out,
        r#"<line x1="0" y1="{bottom}" x2="{plot}" y2="{bottom}" stroke-width="1" {0}/><line x1="0" y1="{CHART_TOP}" x2="0" y2="{bottom}" stroke-width="1" {0}/>"#,
        paint("stroke", grid)
    );
    #[expect(clippy::cast_precision_loss, reason = "at most 30 samples")]
    let points: Vec<(f32, f32)> = samples
        .iter()
        .enumerate()
        .map(|(index, ms)| {
            let span = samples.len().saturating_sub(1).max(1) as f32;
            (index as f32 / span * plot, y_of(*ms as f32, max))
        })
        .collect();
    if let Some(((x, y), rest)) = points.split_first() {
        let mut path = format!("M {x},{y}");
        for (x, y) in rest {
            let _ = write!(path, " L {x},{y}");
        }
        let _ = write!(
            out,
            r#"<path d="{path}" fill="none" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" {}/>"#,
            paint("stroke", green)
        );
    }
    for (x, y) in &points {
        let _ = write!(
            out,
            r#"<circle cx="{x}" cy="{y}" r="2" {}/>"#,
            paint("fill", green)
        );
    }
    out.push_str("</svg>");
    out
}

/// Draws the popout.
pub fn view<'a>(model: &DetailsModel) -> Element<'a, Message> {
    let header = row![
        text(t(TITLE))
            .size(TITLE_SIZE)
            .font(FONT_SANS_SEMIBOLD)
            .width(Fill),
        button(
            container(
                svg(icons::svg(IconName::X))
                    .width(CLOSE_GLYPH)
                    .height(CLOSE_GLYPH)
                    .style(|theme: &Theme, _| svg::Style {
                        color: Some(theme.colors().text_primary_muted),
                    }),
            )
            .center(Fill),
        )
        .width(CLOSE_BUTTON)
        .height(CLOSE_BUTTON)
        .padding(0)
        .on_press(Message::ToggleDetails)
        .style(|theme: &Theme, status| button::Style {
            background: matches!(status, button::Status::Hovered | button::Status::Pressed)
                .then(|| theme.colors().background_modifier_hover.into()),
            border: border::rounded(theme.tokens().radii.sm),
            ..button::Style::default()
        }),
    ]
    .align_y(Center);

    let mut rows = Column::new().spacing(ROWS_GAP);
    if let Some(id) = &model.connection_id {
        let device = row![
            svg(icons::svg(if model.is_mobile {
                IconName::DeviceMobile
            } else {
                IconName::Desktop
            }))
            .width(14)
            .height(14)
            .style(|theme: &Theme, _| svg::Style {
                color: Some(theme.colors().text_primary),
            }),
            value(id.clone()),
        ]
        .spacing(4)
        .align_y(Center);
        rows = rows.push(stat(msg!("Device:"), device.into()));
    }
    rows = rows.push(stat(
        msg!("Current ping:"),
        value(model.current_ping.clone()),
    ));
    if let Some(average) = &model.average_ping {
        rows = rows.push(stat(msg!("Average ping:"), value(average.clone())));
    }
    if let Some(duration) = &model.duration {
        rows = rows.push(stat(msg!("Duration:"), value(duration.clone())));
    }
    rows = rows.push(stat(
        msg!("Participants:"),
        value(model.participants.to_string()),
    ));
    rows = rows.push(stat(msg!("Endpoint:"), endpoint_badge(&model.endpoint)));
    let session = column![
        text(t(msg!("Session")))
            .size(SECTION_TITLE_SIZE)
            .line_height(Pixels(SECTION_TITLE_LINE_HEIGHT))
            .font(FONT_SANS_BOLD)
            .style(|theme: &Theme| text::Style {
                color: Some(theme.colors().text_tertiary),
            }),
        rows,
    ]
    .spacing(SECTION_GAP);

    let content = Column::new()
        .push(header)
        .push((!model.graph.is_empty()).then(|| chart(&model.graph)))
        .push(session)
        .spacing(GAP);
    container(content)
        .width(DARK.layout.sidebar_width)
        .padding(PADDING)
        .style(|theme: &Theme| {
            let colors = theme.colors();
            container::Style {
                background: Some(colors.background_tertiary.into()),
                text_color: Some(colors.text_primary),
                border: border::rounded(RADIUS)
                    .width(1)
                    .color(colors.background_modifier_accent),
                ..container::Style::default()
            }
        })
        .into()
}

/// A stat row: the label on the left, the value pushed to the right.
fn stat<'a>(label: &'static str, value: Element<'a, Message>) -> Element<'a, Message> {
    row![
        text(t(label))
            .size(STAT_SIZE)
            .line_height(Pixels(STAT_LINE_HEIGHT))
            .wrapping(Wrapping::None)
            .style(|theme: &Theme| text::Style {
                color: Some(theme.colors().text_secondary),
            }),
        space().width(Fill),
        value,
    ]
    .spacing(8)
    .align_y(Center)
    .into()
}

/// `.popoutStatValue`: 600, 12 px, `--text-primary`.
fn value<'a>(label: String) -> Element<'a, Message> {
    text(label)
        .size(STAT_SIZE)
        .line_height(Pixels(STAT_LINE_HEIGHT))
        .font(FONT_SANS_SEMIBOLD)
        .wrapping(Wrapping::None)
        .into()
}

/// The endpoint in green with a lock before it; a click copies it.
fn endpoint_badge<'a>(endpoint: &str) -> Element<'a, Message> {
    let badge = row![
        svg(icons::svg(IconName::Lock))
            .width(LOCK_GLYPH)
            .height(LOCK_GLYPH)
            .style(|theme: &Theme, _| svg::Style {
                color: Some(theme.colors().status_online),
            }),
        text(endpoint.to_owned())
            .size(STAT_SIZE)
            .line_height(Pixels(STAT_LINE_HEIGHT))
            .font(FONT_SANS_BOLD)
            .wrapping(Wrapping::None)
            .style(|theme: &Theme| text::Style {
                color: Some(theme.colors().status_online),
            }),
    ]
    .spacing(4)
    .align_y(Center);
    mouse_area(container(badge).padding(Padding::from([2, 4])))
        .on_press(Message::CopyEndpoint(endpoint.to_owned()))
        .interaction(iced::mouse::Interaction::Pointer)
        .into()
}

/// The ping graph: the scale's labels, then the plot.
fn chart<'a>(samples: &[u32]) -> Element<'a, Message> {
    let max = scale_max(samples);
    let labels = grid_values(samples).into_iter().fold(
        Stack::new().width(CHART_LEFT).height(CHART_HEIGHT),
        |labels, value| {
            #[expect(clippy::cast_precision_loss, reason = "small values")]
            let top = y_of(value as f32, max) - GRID_TEXT_LINE_HEIGHT / 2.0;
            labels.push(
                container(
                    text(format_millis(value))
                        .size(GRID_TEXT_SIZE)
                        .line_height(Pixels(GRID_TEXT_LINE_HEIGHT))
                        .wrapping(Wrapping::None)
                        .style(|theme: &Theme| text::Style {
                            color: Some(theme.colors().text_tertiary),
                        }),
                )
                .width(Fill)
                .align_right(Fill)
                .padding(Padding {
                    top: top.max(0.0),
                    right: 5.0,
                    ..Padding::ZERO
                }),
            )
        },
    );
    let plot = svg(svg::Handle::from_memory(graph_svg(samples).into_bytes()))
        .width(Fill)
        .height(CHART_HEIGHT)
        .content_fit(ContentFit::Fill);
    stack![row![labels, plot]].into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn durations_read_as_the_original() {
        assert_eq!(format_duration(0), "0:00");
        assert_eq!(format_duration(65), "1:05");
        assert_eq!(format_duration(3600 + 2 * 60 + 3), "1:02:03");
        assert_eq!(format_duration(-5), "0:00");
    }

    #[test]
    fn endpoint_keeps_host_and_port() {
        assert_eq!(
            strip_endpoint("wss://fluxer.example/livekit"),
            "fluxer.example"
        );
        assert_eq!(
            strip_endpoint("wss://fluxer.example:7880/livekit"),
            "fluxer.example:7880"
        );
        assert_eq!(strip_endpoint("not a url"), "not a url");
    }

    #[test]
    fn graph_scale_and_points() {
        assert_eq!(grid_values(&[30, 50, 40]), [0, 15, 30, 45, 60]);
        assert_eq!(grid_values(&[]), [0, 3, 5, 8, 10]);
        let svg = graph_svg(&[30, 50, 40]);
        assert_eq!(svg.matches("<circle").count(), 3);
        assert_eq!(svg.matches("<path").count(), 1);
        // The highest sample sits a sixth of the plot below its top (50 of 60).
        assert!(svg.contains("L 125,25"), "{svg}");
        assert_eq!(graph_svg(&[]).matches("<path").count(), 0);
    }
}
