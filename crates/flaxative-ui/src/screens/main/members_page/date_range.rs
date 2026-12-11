//! "Custom date range" of the members page's "Member since" filter
//! (`fork:fluxer_app/src/features/guild/components/modals/guild_tabs/GuildMembersDateRangeModal.tsx`):
//! "After date" and "Before date", "Clear" and "Apply".
//!
//! Each field is the date and time picker (`DateTimePickerField`,
//! [`crate::widgets::date_time_picker`], #1548) in the local time zone; an empty one leaves
//! that bound open. The pickers keep the two dates in order as the original's do (the after
//! date's `maxDate` is the before date's day, the before date's `minDate` the after date's);
//! on the same day the times can still cross, and "Apply" refuses a before date earlier than
//! the after date ([`OUT_OF_ORDER`]). "Apply" sets the filter to the two dates
//! (`SetJoined(Custom { from, to })`, either open; both open is no filter), "Clear" removes
//! it; both close the modal, as do its X, Escape and the backdrop.
//!
//! [`parse`] and [`format`] stay for the data-request wizard's text date fields.

use flaxative_core::UserAction;
use flaxative_core::admin::AdminAction;
use flaxative_core::admin::members::{
    CUSTOM_RANGE_AFTER, CUSTOM_RANGE_BEFORE, CUSTOM_RANGE_TITLE, DateFilter, MembersPageAction,
};
use flaxative_i18n::{msg, t};
use iced::widget::column;
use time::{Date, Month, OffsetDateTime, PrimitiveDateTime, Time, UtcOffset};

use crate::Element;
use crate::widgets::date_time_picker::{self, Event, Picker};
use crate::widgets::{button, modal};

/// `SELECT_A_DATE_AND_TIME_DESCRIPTOR`: an empty field's placeholder.
pub const PLACEHOLDER: &str = date_time_picker::PLACEHOLDER;
/// The footer's buttons.
pub const CLEAR: &str = msg!("Clear");
pub const APPLY: &str = msg!("Apply");
/// Under a text date field that is not a date (the data-request wizard's).
pub const INVALID_DATE: &str = msg!("Enter a date as YYYY-MM-DD HH:MM.");
/// Under "Before date" when it is earlier than "After date" on the same day.
pub const OUT_OF_ORDER: &str = msg!("Pick a date after the after date.");

/// `Modal.Content`'s gap between the two fields (`gap: 1rem`).
const FIELD_GAP: f32 = 16.0;

/// The two dates picked (local time), their popovers, whether the before date was earlier
/// than the after date at the last "Apply", and the local time when the modal opened (the
/// calendars' today).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Form {
    pub after: Option<PrimitiveDateTime>,
    pub before: Option<PrimitiveDateTime>,
    pub after_picker: Picker,
    pub before_picker: Picker,
    pub out_of_order: bool,
    pub now: PrimitiveDateTime,
}

/// What the user did in the modal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Message {
    After(Event),
    Before(Event),
    Clear,
    Apply,
    /// The X, Escape, the backdrop.
    Close,
}

/// Unix seconds `at` as the local time in `offset`.
fn local(at: i64, offset: UtcOffset) -> Option<PrimitiveDateTime> {
    let when = OffsetDateTime::from_unix_timestamp(at)
        .ok()?
        .to_offset(offset);
    Some(PrimitiveDateTime::new(when.date(), when.time()))
}

impl Form {
    /// The modal for `filter`: a custom range's dates (`initialGte`, `initialLte`), else
    /// empty fields; `now` (Unix seconds) is today in the calendars.
    #[must_use]
    pub fn open(filter: DateFilter, offset: UtcOffset, now: i64) -> Self {
        let (after, before) = match filter {
            DateFilter::Custom { from, to } => (from, to),
            _ => (None, None),
        };
        Self {
            after: after.and_then(|at| local(at, offset)),
            before: before.and_then(|at| local(at, offset)),
            after_picker: Picker::default(),
            before_picker: Picker::default(),
            out_of_order: false,
            now: local(now, offset).unwrap_or(PrimitiveDateTime::MIN),
        }
    }
}

/// `at` (Unix seconds) as the fields write it: `YYYY-MM-DD HH:MM` in `offset`.
#[must_use]
pub fn format(at: i64, offset: UtcOffset) -> String {
    let Ok(when) = OffsetDateTime::from_unix_timestamp(at) else {
        return String::new();
    };
    let when = when.to_offset(offset);
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}",
        when.year(),
        u8::from(when.month()),
        when.day(),
        when.hour(),
        when.minute()
    )
}

/// A field's text that is not a date.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InvalidDate;

/// A field's text as Unix seconds (`Math.floor(date.getTime() / 1000)`): `Ok(None)` when
/// empty, [`InvalidDate`] when it is not `YYYY-MM-DD` with an optional `HH:MM` in `offset`.
pub fn parse(field: &str, offset: UtcOffset) -> Result<Option<i64>, InvalidDate> {
    let field = field.trim();
    if field.is_empty() {
        return Ok(None);
    }
    let (date, time) = match field.split_once([' ', 'T']) {
        Some((date, time)) => (date, Some(time.trim())),
        None => (field, None),
    };
    let number = |part: &str| part.parse::<u16>().map_err(|_| InvalidDate);
    let mut parts = date.split('-');
    let (Some(year), Some(month), Some(day), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return Err(InvalidDate);
    };
    let month = Month::try_from(u8::try_from(number(month)?).map_err(|_| InvalidDate)?)
        .map_err(|_| InvalidDate)?;
    let date = Date::from_calendar_date(
        i32::from(number(year)?),
        month,
        u8::try_from(number(day)?).map_err(|_| InvalidDate)?,
    )
    .map_err(|_| InvalidDate)?;
    let time = match time {
        None => Time::MIDNIGHT,
        Some(time) => {
            let (hour, minute) = time.split_once(':').ok_or(InvalidDate)?;
            Time::from_hms(
                u8::try_from(number(hour)?).map_err(|_| InvalidDate)?,
                u8::try_from(number(minute)?).map_err(|_| InvalidDate)?,
                0,
            )
            .map_err(|_| InvalidDate)?
        }
    };
    Ok(Some(
        PrimitiveDateTime::new(date, time)
            .assume_offset(offset)
            .unix_timestamp(),
    ))
}

fn joined(filter: DateFilter) -> Vec<UserAction> {
    vec![UserAction::Admin(AdminAction::MembersPage(
        MembersPageAction::SetJoined(filter),
    ))]
}

/// Applies `message` to the open modal and says what the store is told.
pub fn update(form: &mut Option<Form>, message: Message, offset: UtcOffset) -> Vec<UserAction> {
    let Some(open) = form.as_mut() else {
        return Vec::new();
    };
    match message {
        Message::After(event) => {
            // `maxDate={beforeDate}`; one popover at a time.
            if event == Event::Toggle {
                open.before_picker.open = false;
            }
            let max = open.before.map(|before| before.date());
            if let Some(value) = date_time_picker::update(
                &mut open.after_picker,
                event,
                open.after,
                None,
                max,
                open.now,
            ) {
                open.after = Some(value);
                open.out_of_order = false;
            }
            Vec::new()
        }
        Message::Before(event) => {
            if event == Event::Toggle {
                open.after_picker.open = false;
            }
            let min = open.after.map(|after| after.date());
            if let Some(value) = date_time_picker::update(
                &mut open.before_picker,
                event,
                open.before,
                min,
                None,
                open.now,
            ) {
                open.before = Some(value);
                open.out_of_order = false;
            }
            Vec::new()
        }
        Message::Close => {
            *form = None;
            Vec::new()
        }
        Message::Clear => {
            *form = None;
            joined(DateFilter::Any)
        }
        Message::Apply => {
            let at = |value: Option<PrimitiveDateTime>| {
                value.map(|value| value.assume_offset(offset).unix_timestamp())
            };
            let (from, to) = (at(open.after), at(open.before));
            open.out_of_order = matches!((from, to), (Some(from), Some(to)) if from > to);
            if open.out_of_order {
                return Vec::new();
            }
            *form = None;
            joined(if from.is_none() && to.is_none() {
                DateFilter::Any
            } else {
                DateFilter::Custom { from, to }
            })
        }
    }
}

/// `base` with the modal over it.
pub fn over<'a, M: Clone + 'a>(
    base: Element<'a, M>,
    form: &Form,
    wrap: impl Fn(Message) -> M + Clone + 'a,
) -> Element<'a, M> {
    let close = wrap(Message::Close);
    modal::over(base, view(form).map(wrap), close)
}

/// The card: `Modal.Root size="small"`, the two pickers, "Clear" and "Apply".
pub fn view<'a>(form: &Form) -> Element<'a, Message> {
    let today = form.now.date();
    let after_day = form.after.map(|after| after.date());
    let before_day = form.before.map(|before| before.date());
    let fields = column![
        date_time_picker::view(
            t(CUSTOM_RANGE_AFTER),
            form.after,
            &form.after_picker,
            None,
            before_day,
            today,
            None,
        )
        .map(Message::After),
        date_time_picker::view(
            t(CUSTOM_RANGE_BEFORE),
            form.before,
            &form.before_picker,
            after_day,
            None,
            today,
            form.out_of_order.then(|| t(OUT_OF_ORDER).to_owned()),
        )
        .map(Message::Before),
    ]
    .spacing(FIELD_GAP);
    modal::card(
        t(CUSTOM_RANGE_TITLE),
        Some(Message::Close),
        fields.into(),
        vec![
            button::secondary(t(CLEAR)).on_press(Message::Clear).into(),
            button::primary(t(APPLY)).on_press(Message::Apply).into(),
        ],
        modal::SMALL,
    )
}
