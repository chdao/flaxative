//! The community and channel settings: one full-screen layout for both
//! (`DLG/shared/DesktopEntitySettingsView.tsx`), its sidebar and header, and the
//! unsaved-changes bar that takes the header's place while the open tab has changes.
//!
//! - [`shell`]: the layout ([`shell::view`]) over plain UI models ([`ShellModel`]): the
//!   entity's name, groups of rows, a danger row, or the caller's own sidebar instead.
//! - [`bar`]: the unsaved-changes bar ([`BarModel`]) and its flash.
//!
//! - [`guild`]: the community settings screen over the shell, and its pages.
//! - [`channel`]: the channel and category settings screen over the shell, and its pages.
//! - [`invite_list`]: the list of invites of the community and channel Invites tabs.
//! - [`permission_list`]: the permission groups, rows and search of the role editor and
//!   the channel Permissions tab.
//!
//! The tabs' pages come with the screens that use the shell.

pub mod bar;
pub mod channel;
pub mod guild;
pub mod invite_list;
pub mod permission_list;
pub mod shell;

pub use self::bar::BarModel;
pub use self::shell::{Message, NavGroup, NavItem, ShellModel};
