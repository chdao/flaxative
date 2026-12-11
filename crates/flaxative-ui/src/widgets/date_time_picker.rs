//! The date and time field (`fluxer_app/src/features/ui/components/form/
//! DateTimePickerField.{tsx,module.css}`, its calendar `react-day-picker`'s `DayPicker`):
//! the label, a read-only box with the value ("Oct 1, 2026, 12:00 AM", `dateStyle:
//! 'medium', timeStyle: 'short'`) or "Select a date and time", and the calendar button,
//! which opens the popover under the box: the month with its previous and next buttons, the
//! weekdays, the days (the month's weeks, the neighbouring months' days muted, today bold,
//! the value's day filled, the days outside `min`..`max` faded and not pickable), and
//! "Time" with an `HH:MM` field.
//!
//! ```text
//! After date
//! +--------------------------------+----+
//! | Oct 1, 2026, 12:00 AM          | [] |
//! +--------------------------------+----+
//!   +------------------------------+
//!   | <      October 2026        > |
//!   | Su Mo Tu We Th Fr Sa         |
//!   | 27 28 29 30  1  2  3         |
//!   |  …                           |
//!   | Time [00:00            ]     |
//!   +------------------------------+
//! ```
//!
//! A day keeps the value's time (the current time without a value); a time keeps the
//! value's day (today without one); each sends the new value at once, and the popover stays
//! open until a press outside it, Escape or the button. What the popover shows (open, the
//! month, the time being typed) is the caller's [`Picker`], so that it can be set from
//! outside (a test, a screenshot).

use flaxative_i18n::{msg, t, tc};
use iced::widget::{Column, Row, button, column, container, row, space, svg, text, text_input};
use iced::{Center, Fill, Length, Pixels, Shadow, Vector, border};
use time::{Date, Month, PrimitiveDateTime, Time};

use crate::Element;
use crate::theme::fonts::{FONT_SANS_BOLD, FONT_SANS_MEDIUM, FONT_SANS_SEMIBOLD};
use crate::theme::icons::{self, IconName};
use crate::theme::{Theme, palette};
use crate::widgets::stateful::Stateful;
use crate::widgets::text_input::error_text;

/// `SELECT_A_DATE_AND_TIME_DESCRIPTOR`.
pub const PLACEHOLDER: &str = msg!("Select a date and time");
/// `TIME_DESCRIPTOR`.
pub const TIME: &str = msg!("Time");
/// `OPEN_DATE_PICKER_DESCRIPTOR`: the calendar button's tooltip.
pub const OPEN_DATE_PICKER: &str = msg!("Open date picker");
/// The weekdays' heads (`react-day-picker`'s `en-US`, Sunday first), drawn with
/// [`WEEKDAY_CONTEXT`] (the client's own messages: the original asks `Intl`).
pub const WEEKDAYS: [&str; 7] = [
    msg!(ctx: "calendar-weekday-short", "Su"),
    msg!(ctx: "calendar-weekday-short", "Mo"),
    msg!(ctx: "calendar-weekday-short", "Tu"),
    msg!(ctx: "calendar-weekday-short", "We"),
    msg!(ctx: "calendar-weekday-short", "Th"),
    msg!(ctx: "calendar-weekday-short", "Fr"),
    msg!(ctx: "calendar-weekday-short", "Sa"),
];
/// The context of [`WEEKDAYS`].
const WEEKDAY_CONTEXT: &str = "calendar-weekday-short";
/// The months' short names in the box's value, drawn with [`SHORT_MONTH_CONTEXT`].
const SHORT_MONTHS: [&str; 12] = [
    msg!(ctx: "calendar-month-short", "Jan"),
    msg!(ctx: "calendar-month-short", "Feb"),
    msg!(ctx: "calendar-month-short", "Mar"),
    msg!(ctx: "calendar-month-short", "Apr"),
    msg!(ctx: "calendar-month-short", "May"),
    msg!(ctx: "calendar-month-short", "Jun"),
    msg!(ctx: "calendar-month-short", "Jul"),
    msg!(ctx: "calendar-month-short", "Aug"),
    msg!(ctx: "calendar-month-short", "Sep"),
    msg!(ctx: "calendar-month-short", "Oct"),
    msg!(ctx: "calendar-month-short", "Nov"),
    msg!(ctx: "calendar-month-short", "Dec"),
];
/// The context of [`SHORT_MONTHS`].
const SHORT_MONTH_CONTEXT: &str = "calendar-month-short";
/// The months' names in the calendar's caption, drawn with [`MONTH_CONTEXT`].
const MONTHS: [&str; 12] = [
    msg!(ctx: "calendar-month", "January"),
    msg!(ctx: "calendar-month", "February"),
    msg!(ctx: "calendar-month", "March"),
    msg!(ctx: "calendar-month", "April"),
    msg!(ctx: "calendar-month", "May"),
    msg!(ctx: "calendar-month", "June"),
    msg!(ctx: "calendar-month", "July"),
    msg!(ctx: "calendar-month", "August"),
    msg!(ctx: "calendar-month", "September"),
    msg!(ctx: "calendar-month", "October"),
    msg!(ctx: "calendar-month", "November"),
    msg!(ctx: "calendar-month", "December"),
];
/// The context of [`MONTHS`].
const MONTH_CONTEXT: &str = "calendar-month";

/// `.inputWrapper { height: 2.75rem; border-radius: 0.5rem }`.
const BOX_HEIGHT: f32 = 44.0;
const BOX_RADIUS: f32 = 8.0;
/// `.calendarButton { width: 3rem }`, its icon 18 px.
const BUTTON_WIDTH: f32 = 48.0;
const BUTTON_ICON: f32 = 18.0;
/// `.fieldset { gap: 0.25rem }`, `.inputContainer { gap: 0.375rem }`.
const LABEL_GAP: f32 = 4.0;
/// `--rdp-day-size: 2.25rem`; the day button 0.25rem smaller; the weekday row 1.75rem.
const DAY: f32 = 36.0;
const DAY_BUTTON: f32 = 32.0;
const WEEKDAY_HEIGHT: f32 = 28.0;
/// `.rdpButtonPrevious` / `.rdpButtonNext`: 1.75rem, the chevron 1rem.
const NAV_BUTTON: f32 = 28.0;
const NAV_ICON: f32 = 16.0;
/// `.calendarContainer { padding: 0.75rem; border-radius: 0.5rem }`.
const CARD_PADDING: f32 = 12.0;
const CARD_RADIUS: f32 = 8.0;

/// What the popover of one field shows: the caller keeps it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Picker {
    /// The popover is open.
    pub open: bool,
    /// The month it shows (its first day); `None` until it opens.
    pub month: Option<Date>,
    /// The time field's text while it is typed.
    pub time: String,
}

/// What the user did with a field.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    /// The calendar button.
    Toggle,
    /// A press outside the popover, or Escape.
    Dismiss,
    Previous,
    Next,
    /// A day of the calendar.
    Day(Date),
    /// The time field's text.
    Time(String),
}

/// The first day of `date`'s month.
fn first_of(date: Date) -> Date {
    date.replace_day(1).unwrap_or(date)
}

/// `HH:MM`.
#[must_use]
pub fn time_text(time: Time) -> String {
    format!("{:02}:{:02}", time.hour(), time.minute())
}

/// `HH:MM` (one or two digits each) as a time.
#[must_use]
pub fn parse_time(text: &str) -> Option<Time> {
    let (hour, minute) = text.trim().split_once(':')?;
    if minute.len() != 2 || hour.is_empty() || hour.len() > 2 {
        return None;
    }
    Time::from_hms(hour.parse().ok()?, minute.parse().ok()?, 0).ok()
}

/// The value as the box shows it (`dateStyle: 'medium', timeStyle: 'short'` in `en-US`):
/// "Oct 1, 2026, 12:00 AM".
#[must_use]
pub fn display(value: PrimitiveDateTime) -> String {
    let month = tc(
        SHORT_MONTH_CONTEXT,
        SHORT_MONTHS[usize::from(u8::from(value.month())) - 1],
    );
    let (hour, minute) = (value.hour(), value.minute());
    let (twelve, half) = match hour {
        0 => (12, "AM"),
        1..=11 => (hour, "AM"),
        12 => (12, "PM"),
        _ => (hour - 12, "PM"),
    };
    format!(
        "{month} {}, {}, {twelve}:{minute:02} {half}",
        value.day(),
        value.year()
    )
}

/// The month after (`by` 1) or before (`by` -1) the first day `month`.
fn shift(month: Date, by: i8) -> Date {
    let (mut year, mut number) = (month.year(), i16::from(u8::from(month.month())));
    number += i16::from(by);
    if number < 1 {
        number = 12;
        year -= 1;
    } else if number > 12 {
        number = 1;
        year += 1;
    }
    let month_of = u8::try_from(number)
        .ok()
        .and_then(|number| Month::try_from(number).ok())
        .unwrap_or(Month::January);
    Date::from_calendar_date(year, month_of, 1).unwrap_or(month)
}

/// Applies `event` to the field whose value is `value`, between `min` and `max`, `now`
/// being the local time: the new value, if it changed.
pub fn update(
    picker: &mut Picker,
    event: Event,
    value: Option<PrimitiveDateTime>,
    min: Option<Date>,
    max: Option<Date>,
    now: PrimitiveDateTime,
) -> Option<PrimitiveDateTime> {
    match event {
        Event::Toggle => {
            picker.open = !picker.open;
            if picker.open {
                // `defaultMonth={value}`, else today's.
                picker.month = Some(first_of(value.map_or(now.date(), PrimitiveDateTime::date)));
                picker.time = time_text(value.map_or(Time::MIDNIGHT, PrimitiveDateTime::time));
            }
            None
        }
        Event::Dismiss => {
            picker.open = false;
            None
        }
        Event::Previous | Event::Next => {
            let month = picker.month.unwrap_or_else(|| first_of(now.date()));
            let next = shift(month, if event == Event::Next { 1 } else { -1 });
            // `startMonth={minDate}`, `endMonth={maxDate}`.
            let allowed = min.is_none_or(|min| next >= first_of(min))
                && max.is_none_or(|max| next <= first_of(max));
            if allowed {
                picker.month = Some(next);
            }
            None
        }
        Event::Day(day) => {
            if min.is_some_and(|min| day < min) || max.is_some_and(|max| day > max) {
                return None;
            }
            // `handleDaySelect`: the value's time, else the current one.
            let time = value.map_or(now.time(), PrimitiveDateTime::time);
            let time = Time::from_hms(time.hour(), time.minute(), 0).unwrap_or(Time::MIDNIGHT);
            picker.month = Some(first_of(day));
            picker.time = time_text(time);
            Some(PrimitiveDateTime::new(day, time))
        }
        Event::Time(text) => {
            let parsed = parse_time(&text);
            picker.time = text;
            // `handleTimeChange`: the value's day, else today.
            parsed.map(|time| {
                PrimitiveDateTime::new(value.map_or(now.date(), |value| value.date()), time)
            })
        }
    }
}

/// The field: `label`, the box with `value`, the popover while `picker` is open, `error`
/// under it; `today` is underlined in the calendar.
pub fn view<'a>(
    label: &str,
    value: Option<PrimitiveDateTime>,
    picker: &Picker,
    min: Option<Date>,
    max: Option<Date>,
    today: Date,
    error: Option<String>,
) -> Element<'a, Event> {
    let shown = value.map(display);
    let invalid = error.is_some();
    let open = picker.open;
    let field_box = Stateful::owned(
        || (),
        move |(): &()| input_box(shown.clone(), invalid, open),
        |(): &mut (), event: Event| Some(event),
    )
    .overlay({
        let picker = picker.clone();
        move |(): &(), _anchor| {
            picker
                .open
                .then(|| calendar(&picker, value, min, max, today))
        }
    })
    .dismiss(Event::Dismiss);
    column![
        text(label.to_owned())
            .size(14)
            .line_height(Pixels(20.0))
            .font(FONT_SANS_MEDIUM),
        Element::from(field_box),
    ]
    .push(error.map(error_text))
    .spacing(LABEL_GAP)
    .into()
}

/// `.inputWrapper`: the value or the placeholder, the divider, the calendar button.
fn input_box<'a>(shown: Option<String>, invalid: bool, open: bool) -> Element<'a, Event> {
    let has_value = shown.is_some();
    let value = text(shown.unwrap_or_else(|| t(PLACEHOLDER).to_owned()))
        .size(14)
        .line_height(Pixels(20.0))
        .style(move |theme: &Theme| text::Style {
            color: Some(if has_value {
                theme.colors().text_primary
            } else {
                theme.colors().text_primary_muted
            }),
        });
    let divider = container(space())
        .width(1)
        .height(Fill)
        .style(|theme: &Theme| container::Style {
            background: Some(theme.colors().background_modifier_accent.into()),
            ..container::Style::default()
        });
    let calendar_button = crate::widgets::tooltip::tooltip_for(
        button(
            container(
                svg(icons::svg(IconName::CalendarBlank))
                    .width(BUTTON_ICON)
                    .height(BUTTON_ICON)
                    .style(|theme: &Theme, status| svg::Style {
                        color: Some(match status {
                            svg::Status::Hovered => theme.colors().text_primary,
                            svg::Status::Idle => theme.colors().text_tertiary,
                        }),
                    }),
            )
            .center(Fill),
        )
        .width(BUTTON_WIDTH)
        .height(Fill)
        .padding(0)
        .style(|_: &Theme, _| button::Style::default())
        .on_press(Event::Toggle),
        t(OPEN_DATE_PICKER),
        iced::widget::tooltip::Position::Top,
    );
    container(
        row![
            container(value)
                .padding([10.0, 16.0])
                .width(Fill)
                .center_y(Fill),
            divider,
            calendar_button,
        ]
        .height(Fill),
    )
    .height(BOX_HEIGHT)
    .width(Fill)
    .style(move |theme: &Theme| {
        let colors = theme.colors();
        container::Style {
            background: Some(colors.background_tertiary.into()),
            border: border::rounded(BOX_RADIUS).width(1).color(if invalid {
                colors.status_danger
            } else if open {
                colors.background_modifier_accent_focus
            } else {
                colors.background_modifier_accent
            }),
            ..container::Style::default()
        }
    })
    .into()
}

/// The month's days as weeks, Sunday first, from the week of its first day to the week of
/// its last (`showOutsideDays`, no fixed six weeks).
#[must_use]
pub fn weeks(month: Date) -> Vec<[Date; 7]> {
    let first = first_of(month);
    let back = first.weekday().number_days_from_sunday();
    let mut day = first - time::Duration::days(i64::from(back));
    let mut weeks = Vec::new();
    loop {
        let mut week = [day; 7];
        for slot in &mut week {
            *slot = day;
            day = day.next_day().unwrap_or(day);
        }
        weeks.push(week);
        // Done once the next week starts in another month than this one.
        if day.month() != first.month() {
            break;
        }
    }
    weeks
}

/// The popover (`.calendarContainer`).
fn calendar<'a>(
    picker: &Picker,
    value: Option<PrimitiveDateTime>,
    min: Option<Date>,
    max: Option<Date>,
    today: Date,
) -> Element<'a, Event> {
    let month = picker.month.unwrap_or_else(|| first_of(today));
    let previous = min.is_none_or(|min| shift(month, -1) >= first_of(min));
    let next = max.is_none_or(|max| shift(month, 1) <= first_of(max));
    let nav = |icon: IconName, enabled: bool, event: Event| {
        button(
            container(
                svg(icons::svg(icon))
                    .width(NAV_ICON)
                    .height(NAV_ICON)
                    .opacity(if enabled { 1.0_f32 } else { 0.3_f32 })
                    .style(|theme: &Theme, status| svg::Style {
                        color: Some(match status {
                            svg::Status::Hovered => theme.colors().text_primary,
                            svg::Status::Idle => theme.colors().text_tertiary,
                        }),
                    }),
            )
            .center(Fill),
        )
        .width(NAV_BUTTON)
        .height(NAV_BUTTON)
        .padding(0)
        .on_press_maybe(enabled.then_some(event))
        .style(|theme: &Theme, status| button::Style {
            background: matches!(status, button::Status::Hovered)
                .then(|| theme.colors().background_modifier_hover.into()),
            border: border::rounded(theme.tokens().radii.md),
            ..button::Style::default()
        })
    };
    let caption = text(format!(
        "{} {}",
        tc(
            MONTH_CONTEXT,
            MONTHS[usize::from(u8::from(month.month())) - 1]
        ),
        month.year()
    ))
    .size(14)
    .line_height(Pixels(20.0))
    .font(FONT_SANS_SEMIBOLD);
    let header = row![
        nav(IconName::CaretLeft, previous, Event::Previous),
        container(caption).center_x(Fill),
        nav(IconName::CaretRight, next, Event::Next),
    ]
    .height(DAY)
    .padding([0.0, 4.0])
    .align_y(Center);
    let weekdays = Row::with_children(WEEKDAYS.iter().map(|day| {
        container(
            text(tc(WEEKDAY_CONTEXT, day))
                .size(12)
                .line_height(Pixels(16.0))
                .font(FONT_SANS_MEDIUM)
                .style(palette::text::muted),
        )
        .center_x(DAY)
        .center_y(WEEKDAY_HEIGHT)
        .into()
    }));
    let selected = value.map(PrimitiveDateTime::date);
    let mut grid = Column::new().push(weekdays);
    for week in weeks(month) {
        grid = grid.push(Row::with_children(week.iter().map(|&day| {
            day_cell(
                day,
                day.month() != month.month(),
                day == today,
                Some(day) == selected,
                min.is_some_and(|min| day < min) || max.is_some_and(|max| day > max),
            )
        })));
    }
    let time_row = container(
        row![
            text(t(TIME))
                .size(13)
                .line_height(Pixels(16.0))
                .font(FONT_SANS_MEDIUM)
                .style(palette::text::muted),
            text_input("00:00", &picker.time)
                .on_input(Event::Time)
                .size(13)
                .padding([5.0, 8.0])
                .width(Fill)
                .style(|theme: &Theme, _| {
                    let colors = theme.colors();
                    text_input::Style {
                        background: colors.background_secondary.into(),
                        border: border::rounded(theme.tokens().radii.md)
                            .width(1)
                            .color(colors.background_modifier_accent),
                        icon: colors.text_tertiary,
                        placeholder: colors.text_primary_muted,
                        value: colors.text_primary,
                        selection: colors.text_selection,
                    }
                }),
        ]
        .spacing(8)
        .align_y(Center),
    )
    // `.timeRow { padding-top: 0.625rem; margin-top: 0.5rem; border-top }`.
    .padding(iced::Padding {
        top: 10.0,
        ..iced::Padding::ZERO
    });
    let rule = container(space())
        .width(Fill)
        .height(1)
        .style(|theme: &Theme| container::Style {
            background: Some(theme.colors().background_modifier_accent.into()),
            ..container::Style::default()
        });
    container(column![header, grid, space().height(8), rule, time_row].width(Length::Shrink))
        .padding(CARD_PADDING)
        .width(Length::Shrink)
        .style(|theme: &Theme| {
            let colors = theme.colors();
            container::Style {
                background: Some(colors.background_primary.into()),
                text_color: Some(colors.text_primary),
                border: border::rounded(CARD_RADIUS)
                    .width(1)
                    .color(colors.background_modifier_accent),
                shadow: Shadow {
                    color: palette::shadow(0.24),
                    offset: Vector::new(0.0, 8.0),
                    blur_radius: 16.0,
                },
                ..container::Style::default()
            }
        })
        .into()
}

/// One day (`.rdpDay`, `.rdpDayButton` and its `today`, `selected`, `outside`, `disabled`
/// looks).
fn day_cell<'a>(
    day: Date,
    outside: bool,
    today: bool,
    selected: bool,
    disabled: bool,
) -> Element<'a, Event> {
    let label = text(day.day().to_string())
        .size(13)
        .line_height(Pixels(16.0))
        .font(if today {
            FONT_SANS_BOLD
        } else if selected {
            FONT_SANS_SEMIBOLD
        } else {
            crate::theme::fonts::FONT_SANS
        })
        .style(move |theme: &Theme| {
            let colors = theme.colors();
            let color = if selected {
                colors.brand_primary_fill
            } else if outside {
                colors.text_primary_muted.scale_alpha(0.4)
            } else {
                colors.text_primary
            };
            text::Style {
                color: Some(if disabled {
                    color.scale_alpha(0.25)
                } else {
                    color
                }),
            }
        });
    // `.rdpToday`: underlined in `--brand-primary-foreground`.
    let label: Element<'a, Event> = if today {
        column![
            label,
            container(space())
                .width(14)
                .height(1)
                .style(|theme: &Theme| container::Style {
                    background: Some(theme.colors().brand_primary_foreground.into()),
                    ..container::Style::default()
                }),
        ]
        .spacing(2)
        .align_x(Center)
        .into()
    } else {
        label.into()
    };
    let cell = button(container(label).center(Fill))
        .width(DAY_BUTTON)
        .height(DAY_BUTTON)
        .padding(0)
        .on_press_maybe((!disabled).then_some(Event::Day(day)))
        .style(move |theme: &Theme, status| {
            let colors = theme.colors();
            let background = if selected {
                Some(colors.brand_primary.into())
            } else if matches!(status, button::Status::Hovered) && !disabled {
                Some(colors.background_modifier_hover.into())
            } else {
                None
            };
            button::Style {
                background,
                border: border::rounded(theme.tokens().radii.md),
                ..button::Style::default()
            }
        });
    container(cell).center(DAY).into()
}
