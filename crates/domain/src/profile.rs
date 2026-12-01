pub const MAX_DISPLAY_NAME_CHARS: usize = 40;

/// Apply the profile editor’s character limit without splitting UTF-8 characters.
pub fn limit_display_name(mut name: String) -> String {
    if let Some((offset, _)) = name.char_indices().nth(MAX_DISPLAY_NAME_CHARS) {
        name.truncate(offset);
    }
    name
}
