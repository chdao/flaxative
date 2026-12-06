# Default avatars

`0.png` to `5.png` are the web app's default avatars, copied unchanged from
`fluxer_app/src/media/images/avatars/` in the Fluxer fork (AGPL-3.0-or-later, like the rest of
the fork). A user without an avatar gets the file numbered `user id % 6`
(`flaxative_core::media_urls::default_avatar_index`).

The files are 512×512; `src/widgets/avatar.rs` scales them once at first use. The fork's
`neutral/` set (used by instances with custom branding) is not bundled.
