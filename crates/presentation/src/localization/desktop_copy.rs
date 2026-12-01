use super::{chat_media_caption, select, tr};
use campfire_application::{chat::MediaKind, session::DialogLabels};

/// Resolves notification and chooser copy on the session owner's thread.
pub struct DesktopCopy;

impl campfire_application::session::DesktopCopy for DesktopCopy {
    fn select_language(&self, code: &str) {
        select(code);
    }

    fn dialog_labels(&self) -> DialogLabels {
        DialogLabels {
            attachments: tr!(choose_files_to_attach),
            avatar: tr!(choose_a_campfire_avatar),
            avatar_filter: tr!(png_and_jpeg_images),
            backup: tr!(campfire_backup),
            backup_filter: tr!(campfire_backup_2),
        }
    }

    fn chat_media_caption(&self, text: &str, kind: MediaKind, name: &str) -> Option<String> {
        chat_media_caption(text, kind, name)
    }

    fn files_caption(&self, count: usize) -> String {
        tr!(files_3, count)
    }

    fn image_caption(&self) -> String {
        tr!(image_sent).into()
    }

    fn incoming_call_caption(&self) -> String {
        tr!(someone_is_calling_you).into()
    }
    fn mention_caption(&self, content: &str) -> String {
        tr!(mention_notification_preview, content = content)
    }
}
