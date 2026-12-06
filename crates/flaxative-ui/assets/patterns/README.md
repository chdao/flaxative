# Background patterns

`i-like-food.svg` is the web app's pattern behind the invite accept modal of a community
without a splash (`InviteAcceptModal.module.css` `.patternImage`), copied unchanged from
`fluxer_app/src/media/images/i-like-food.svg` in the Fluxer fork (AGPL-3.0-or-later, like the
rest of the fork). `src/screens/main/modals/invite_accept.rs` tiles it at 260 px, white at 6 %
(the original's `filter: invert(1); opacity: 0.06` of its black art).
