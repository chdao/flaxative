//! The mention badge: a count on `--status-danger`
//! (`fork:fluxer_app/src/features/ui/components/MentionBadge.module.css`, `.badgeSmall`).

use iced::widget::{container, text};
use iced::{Center, Color, Padding, Pixels, border};

use crate::Element;
use crate::theme::Theme;
use crate::theme::fonts::FONT_SANS_SEMIBOLD;

/// `--mention-badge-small-size: 1.25rem`: the height and the smallest width.
pub const SIZE: f32 = 20.0;
/// `.badge { border-radius: 0.375rem }`.
const RADIUS: f32 = 6.0;
/// `.badgeSmall { font-size: 0.6875rem }`.
const LABEL_SIZE: f32 = 11.0;
/// `.badgeSmall { padding: 0.25rem 0.375rem }`; the height is fixed, so only the sides count.
const PADDING: Padding = Padding {
    top: 0.0,
    right: 6.0,
    bottom: 0.0,
    left: 6.0,
};

/// The badge's text (`formatMentionCount` of the web app's `MentionBadge.tsx`): the number
/// up to 99, "99+" up to 999, then thousands, millions and billions rounded to a whole
/// number ("2K", "1M").
#[must_use]
pub fn format_count(count: u32) -> String {
    /// `n / unit`, rounded half up, without overflow.
    fn rounded(n: u32, unit: u32) -> u32 {
        n / unit + u32::from(n % unit >= unit / 2)
    }
    match count {
        0..=99 => count.to_string(),
        100..=999 => "99+".to_owned(),
        // 999_500 rounds to 1000K, which is written 1M.
        1_000..=999_499 => format!("{}K", rounded(count, 1_000)),
        999_500..=999_499_999 => format!("{}M", rounded(count, 1_000_000)),
        _ => format!("{}B", rounded(count, 1_000_000_000)),
    }
}

/// The badge for `count` unread mentions. Callers leave it out when the count is zero, as
/// the web app does.
pub fn mention<'a, Message: 'a>(count: u32) -> Element<'a, Message> {
    container(
        text(format_count(count))
            .size(LABEL_SIZE)
            .line_height(Pixels(LABEL_SIZE))
            .font(FONT_SANS_SEMIBOLD)
            .align_x(Center),
    )
    .height(SIZE)
    .center_y(SIZE)
    .align_x(Center)
    .padding(PADDING)
    .style(|theme: &Theme| container::Style {
        background: Some(theme.colors().status_danger.into()),
        // `.badge { color: white }`
        text_color: Some(Color::WHITE),
        border: border::rounded(RADIUS),
        ..container::Style::default()
    })
    .into()
}

#[cfg(test)]
mod tests {
    use super::format_count;

    #[test]
    fn counts_are_formatted_like_the_web_app() {
        for (count, text) in [
            (1, "1"),
            (99, "99"),
            (100, "99+"),
            (999, "99+"),
            (1_000, "1K"),
            (1_499, "1K"),
            (1_500, "2K"),
            (999_499, "999K"),
            (999_500, "1M"),
            (1_000_000, "1M"),
            (u32::MAX, "4B"),
        ] {
            assert_eq!(format_count(count), text, "{count}");
        }
    }
}
