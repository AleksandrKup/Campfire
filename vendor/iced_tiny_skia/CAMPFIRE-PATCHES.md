# iced_tiny_skia 0.14.1

The library and normalized manifest are from the [published crate](https://crates.io/crates/iced_tiny_skia/0.14.1)
at [0ecf606](https://github.com/iced-rs/iced/tree/0ecf60664df7b8ac7d7aef5f7279d5323027f693/tiny_skia).
The archive SHA-256 is `c267596d742714b1853cc10c3983a367762816fc4836bd3b79f76ce76787d6f8`.
The accompanying MIT license matches the Iced license in the Campfire notices.

In `engine.rs` and `text.rs`, cached text now intersects the layer and widget
clips, then uses the actual aligned label bounds to decide when to apply the
mask. Previously, scrolling a pick list could draw its text and arrow outside
the dialog. Remove this patch when the upstream software renderer passes
`software_pick_list_text_respects_the_scroll_and_damage_clip`.
