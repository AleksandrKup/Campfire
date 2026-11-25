use crate::chat::media::{ChatMedia, MAX_NAME_CHARACTERS, MediaKind, decode_png, read_png};
use crate::localization::tr;
use crate::ui::controls::{self, Icon};
use crate::ui::keyboard::menu;
use crate::ui::theme::{muted_text_color, surface_color};
use eframe::egui;
use std::{
    borrow::Cow,
    collections::VecDeque,
    fs,
    path::{Path, PathBuf},
};

const ENTRIES_PER_PAGE: usize = 16;
const MAX_TEXTURES: usize = 48;

impl MediaKind {
    fn directory(self) -> &'static str {
        match self {
            Self::Emoji => "Emoji",
            Self::Sticker => "Stickers",
        }
    }

    fn display_size(self) -> f32 {
        match self {
            Self::Emoji => 32.0,
            Self::Sticker => 148.0,
        }
    }
}

fn color_image(image: image::RgbaImage) -> egui::ColorImage {
    egui::ColorImage::from_rgba_unmultiplied(
        [image.width() as usize, image.height() as usize],
        image.as_raw(),
    )
}

struct TextureCache<Key>(VecDeque<(Key, Option<egui::TextureHandle>)>);

impl<Key> Default for TextureCache<Key> {
    fn default() -> Self {
        Self(VecDeque::new())
    }
}

impl<Key: PartialEq> TextureCache<Key> {
    fn get(
        &mut self,
        context: &egui::Context,
        key: Key,
        name: &str,
        image: impl FnOnce() -> Option<egui::ColorImage>,
    ) -> Option<egui::TextureHandle> {
        let entry = self
            .0
            .iter()
            .position(|(cached_key, _)| cached_key == &key)
            .and_then(|index| self.0.remove(index))
            .unwrap_or_else(|| {
                let texture = image()
                    .map(|image| context.load_texture(name, image, egui::TextureOptions::LINEAR));
                (key, texture)
            });
        let texture = entry.1.clone();
        self.0.push_back(entry);
        if self.0.len() > MAX_TEXTURES {
            self.0.pop_front();
        }
        texture
    }
}

struct PackEntry {
    name: String,
    pack: String,
    source: PackEntrySource,
}

enum PackEntrySource {
    Bundled(&'static [u8]),
    Personal(PathBuf),
}

impl PackEntry {
    fn png(&self) -> Option<Cow<'_, [u8]>> {
        match &self.source {
            PackEntrySource::Bundled(png) => Some(Cow::Borrowed(png)),
            PackEntrySource::Personal(path) => read_png(path).map(Cow::Owned),
        }
    }
}

struct BundledMedia {
    kind: MediaKind,
    pack: &'static str,
    name: &'static str,
    png: &'static [u8],
}

const BUNDLED_MEDIA: &[BundledMedia] = include!(concat!(env!("OUT_DIR"), "/bundled_media.rs"));

fn pack_entries(directory: &Path, pack: &str) -> impl Iterator<Item = PackEntry> {
    fs::read_dir(directory)
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .filter(|entry| entry.file_type().is_ok_and(|file_type| file_type.is_file()))
        .filter_map(move |entry| {
            let path = entry.path();
            if !path.extension()?.eq_ignore_ascii_case("png") {
                return None;
            }
            let name = path.file_stem()?.to_str()?.trim();
            if name.is_empty() || name.chars().count() > MAX_NAME_CHARACTERS {
                return None;
            }
            Some(PackEntry {
                name: name.to_owned(),
                pack: pack.to_owned(),
                source: PackEntrySource::Personal(path),
            })
        })
}

pub struct ChatMediaPicker {
    personal: PathBuf,
    panel: Option<MediaKind>,
    entries: Vec<PackEntry>,
    packs: Vec<String>,
    pack_filter: String,
    search: String,
    page: usize,
    preview_textures: TextureCache<String>,
    message_textures: TextureCache<crate::chat::MessageKey>,
    selected: Option<ChatMedia>,
}

impl ChatMediaPicker {
    pub fn new(personal: PathBuf) -> Self {
        Self {
            personal,
            panel: None,
            entries: Vec::new(),
            packs: Vec::new(),
            pack_filter: String::new(),
            search: String::new(),
            page: 0,
            preview_textures: TextureCache::default(),
            message_textures: TextureCache::default(),
            selected: None,
        }
    }

    pub fn selected(&self) -> Option<&ChatMedia> {
        self.selected.as_ref()
    }

    pub fn close_panel(&mut self) -> bool {
        self.panel.take().is_some()
    }

    pub fn clear_selection(&mut self) {
        self.selected = None;
    }

    pub fn reset_room(&mut self) {
        self.close_panel();
        self.clear_selection();
        self.message_textures.0.clear();
    }

    pub fn show_selection(&mut self, interface: &mut egui::Ui) {
        if let Some(media) = &self.selected {
            let remove = interface
                .horizontal(|interface| {
                    if let Some(texture) = self.preview_textures.get(
                        interface.ctx(),
                        "draft".into(),
                        media.name(),
                        || media.rgba().map(color_image),
                    ) {
                        interface.add(egui::Image::new(&texture).max_size(egui::Vec2::splat(28.0)));
                    }
                    interface.label(media.fallback());
                    interface.small_button(tr!(remove)).clicked()
                })
                .inner;
            if remove {
                self.clear_selection();
            }
        }
    }

    pub fn show_toolbar(&mut self, interface: &mut egui::Ui) -> Option<&'static str> {
        let mut anchor = None;
        for (kind, icon, label) in [
            (MediaKind::Emoji, Icon::Smile, tr!(emoji)),
            (MediaKind::Sticker, Icon::Sticker, tr!(stickers)),
        ] {
            let button =
                controls::toolbar_icon(interface, icon, self.panel == Some(kind), false, label);
            if button.clicked() {
                if self.panel == Some(kind) {
                    self.close_panel();
                } else {
                    self.panel = Some(kind);
                    self.search.clear();
                    self.pack_filter.clear();
                    self.reload(kind);
                }
            }
            if self.panel == Some(kind) {
                anchor = Some(button);
            }
        }
        let anchor = anchor?;
        let mut open = true;
        let choice = egui::Popup::from_response(&anchor)
            .align(egui::RectAlign::TOP_END)
            .gap(8.0)
            .open_bool(&mut open)
            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
            .width(362.0)
            .layout(egui::Layout::top_down(egui::Align::Min))
            .frame(
                egui::Frame::popup(interface.style())
                    .fill(surface_color())
                    .corner_radius(14)
                    .inner_margin(12),
            )
            .show(|interface| self.show_panel(interface))
            .and_then(|popup| popup.inner);
        if !open {
            self.close_panel();
        }
        choice
    }

    fn show_panel(&mut self, interface: &mut egui::Ui) -> Option<&'static str> {
        let kind = self.panel?;
        interface.set_width(362.0);
        interface.horizontal(|interface| {
            interface.label(
                egui::RichText::new(if kind == MediaKind::Sticker {
                    tr!(stickers)
                } else {
                    tr!(emoji)
                })
                .strong()
                .size(17.0),
            );
            interface.with_layout(
                egui::Layout::right_to_left(egui::Align::Center),
                |interface| {
                    let menu = controls::toolbar_icon(
                        interface,
                        Icon::More,
                        false,
                        false,
                        tr!(manage_packs),
                    );
                    let popup = egui::Popup::menu(&menu);
                    menu::button(&menu, popup, |interface| {
                        if interface.button(tr!(refresh_packs)).clicked() {
                            self.reload(kind);
                            interface.close();
                        }
                        if interface.button(tr!(open_packs_folder)).clicked() {
                            let path = self.personal.join(kind.directory());
                            if fs::create_dir_all(&path).is_ok() {
                                let _ =
                                    std::process::Command::new("explorer.exe").arg(path).spawn();
                            }
                            interface.close();
                        }
                    });
                },
            );
        });
        if kind == MediaKind::Emoji {
            let mut choice = None;
            interface.horizontal_wrapped(|interface| {
                for emoji in [
                    "😀", "😂", "😍", "😎", "😮", "😢", "❤", "👍", "🔥", "🎉", "👋", "✨",
                ] {
                    let button = egui::Button::new(egui::RichText::new(emoji).size(21.0))
                        .min_size(egui::Vec2::splat(34.0))
                        .frame_when_inactive(false);
                    if interface.add(button).clicked() {
                        choice = Some(emoji);
                    }
                }
            });
            if choice.is_some() {
                self.close_panel();
                return choice;
            }
        }
        if self.entries.is_empty() {
            interface.small(tr!(add_png_files_up_to_512_512_and_96));
            return None;
        }
        interface.horizontal(|interface| {
            let previous_pack = self.pack_filter.clone();
            egui::ComboBox::from_id_salt("chat_media_filter")
                .width(130.0)
                .truncate()
                .selected_text(if self.pack_filter.is_empty() {
                    tr!(all_packs)
                } else {
                    &self.pack_filter
                })
                .show_ui(interface, |interface| {
                    interface.selectable_value(
                        &mut self.pack_filter,
                        String::new(),
                        tr!(all_packs),
                    );
                    for pack in &self.packs {
                        interface.selectable_value(&mut self.pack_filter, pack.clone(), pack);
                    }
                });
            if interface
                .add(
                    egui::TextEdit::singleline(&mut self.search)
                        .desired_width(interface.available_width())
                        .char_limit(MAX_NAME_CHARACTERS)
                        .hint_text(tr!(search_by_name)),
                )
                .changed()
                || previous_pack != self.pack_filter
            {
                self.page = 0;
            }
        });
        let search = self.search.trim().to_lowercase();
        let matches: Vec<_> = self
            .entries
            .iter()
            .enumerate()
            .filter(|(_, entry)| {
                (self.pack_filter.is_empty() || entry.pack == self.pack_filter)
                    && (search.is_empty() || entry.name.to_lowercase().contains(&search))
            })
            .collect();
        if matches.is_empty() {
            interface.small(tr!(no_matches));
            return None;
        }
        let page_count = matches.len().div_ceil(ENTRIES_PER_PAGE);
        self.page = self.page.min(page_count - 1);
        let mut picked = None;
        egui::ScrollArea::vertical()
            .id_salt("chat_media_pack")
            .max_height(206.0)
            .show(interface, |interface| {
                interface.horizontal_wrapped(|interface| {
                    for &(index, entry) in matches
                        .iter()
                        .skip(self.page * ENTRIES_PER_PAGE)
                        .take(ENTRIES_PER_PAGE)
                    {
                        let size = egui::Vec2::splat(if kind == MediaKind::Sticker {
                            56.0
                        } else {
                            42.0
                        });
                        let preview = self.preview_textures.get(
                            interface.ctx(),
                            index.to_string(),
                            &entry.name,
                            || {
                                entry
                                    .png()
                                    .and_then(|png| decode_png(&png))
                                    .map(color_image)
                            },
                        );
                        if let Some(texture) = preview {
                            let button = egui::Button::image(
                                egui::Image::new(&texture)
                                    .max_size(size - egui::Vec2::splat(8.0))
                                    .alt_text(&entry.name),
                            )
                            .min_size(size)
                            .corner_radius(9)
                            .frame_when_inactive(false);
                            if interface.add(button).on_hover_text(&entry.name).clicked() {
                                picked = entry
                                    .png()
                                    .and_then(|png| ChatMedia::from_png(kind, &entry.name, &png));
                            }
                        }
                    }
                });
            });
        if page_count > 1 {
            interface.horizontal(|interface| {
                if interface
                    .add_enabled(self.page > 0, egui::Button::new("‹"))
                    .on_hover_text(tr!(previous_page))
                    .clicked()
                {
                    self.page -= 1;
                }
                interface.label(
                    egui::RichText::new(format!("{} / {page_count}", self.page + 1))
                        .color(muted_text_color()),
                );
                if interface
                    .add_enabled(self.page + 1 < page_count, egui::Button::new("›"))
                    .on_hover_text(tr!(next_page))
                    .clicked()
                {
                    self.page += 1;
                }
            });
        }
        if let Some(media) = picked {
            self.selected = Some(media);
            self.preview_textures.0.retain(|(key, _)| key != "draft");
            self.close_panel();
        }
        None
    }

    fn reload(&mut self, kind: MediaKind) {
        self.preview_textures.0.clear();
        self.entries.clear();
        let directory = self.personal.join(kind.directory());
        self.entries.extend(pack_entries(&directory, tr!(no_pack)));
        for folder in fs::read_dir(&directory)
            .into_iter()
            .flatten()
            .filter_map(Result::ok)
        {
            if folder.file_type().is_ok_and(|file_type| file_type.is_dir()) {
                let name = folder.file_name();
                self.entries
                    .extend(pack_entries(&folder.path(), &name.to_string_lossy()));
            }
        }
        self.entries.extend(
            BUNDLED_MEDIA
                .iter()
                .filter(|media| media.kind == kind)
                .map(|media| PackEntry {
                    name: media.name.to_owned(),
                    pack: media.pack.to_owned(),
                    source: PackEntrySource::Bundled(media.png),
                }),
        );
        // Stable sorting keeps personal replacements first for identical pack and image names.
        self.entries
            .sort_by(|left, right| (&left.pack, &left.name).cmp(&(&right.pack, &right.name)));
        self.entries
            .dedup_by(|left, right| left.pack == right.pack && left.name == right.name);
        self.packs = self
            .entries
            .iter()
            .map(|entry| entry.pack.clone())
            .collect();
        self.packs.dedup();
        if !self.packs.contains(&self.pack_filter) {
            self.pack_filter.clear();
        }
        self.page = 0;
    }

    pub fn remove_message_texture(&mut self, key: &crate::chat::MessageKey) {
        self.message_textures.0.retain(|(cached, _)| cached != key);
    }

    pub fn show_message(
        &mut self,
        interface: &mut egui::Ui,
        key: &crate::chat::MessageKey,
        media: &ChatMedia,
    ) {
        let size = egui::Vec2::splat(
            media
                .kind()
                .display_size()
                .min(interface.available_width().max(1.0)),
        );
        let (rect, response) = interface.allocate_exact_size(size, egui::Sense::hover());
        response.on_hover_text(media.fallback());
        if !interface.is_rect_visible(rect) {
            return;
        }
        if let Some(texture) =
            self.message_textures
                .get(interface.ctx(), key.clone(), media.name(), || {
                    media.rgba().map(color_image)
                })
        {
            let fit = size.x / texture.size_vec2().max_elem();
            let image_rect = egui::Rect::from_center_size(rect.center(), texture.size_vec2() * fit);
            interface.painter().image(
                texture.id(),
                image_rect,
                egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)),
                egui::Color32::WHITE,
            );
        } else {
            interface.put(rect, egui::Label::new(media.fallback()).wrap());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn media_textures_with_the_same_message_id_remain_independent_between_authors() {
        let message = |author: &str| -> crate::networking::room::ChatMessage {
            serde_json::from_value(serde_json::json!({
                "id":"same-id", "author":author, "name":author,
                "text":"", "timestamp":0
            }))
            .unwrap()
        };
        let first = crate::chat::MessageKey::from(&message("first-author"));
        let second = crate::chat::MessageKey::from(&message("second-author"));
        let context = egui::Context::default();
        let mut cache = TextureCache::default();
        let first_texture = cache
            .get(&context, first.clone(), "first", || {
                Some(egui::ColorImage::filled([1, 1], egui::Color32::RED))
            })
            .unwrap();
        let second_texture = cache
            .get(&context, second, "second", || {
                Some(egui::ColorImage::filled([1, 1], egui::Color32::GREEN))
            })
            .unwrap();
        assert_ne!(first_texture.id(), second_texture.id());
        let reused = cache
            .get(&context, first, "first", || {
                panic!("Texture should be reused")
            })
            .unwrap();
        assert_eq!(reused.id(), first_texture.id());
        assert_eq!(cache.0.len(), 2);
    }

    #[test]
    fn bundled_packs_load_without_files_and_personal_packs_can_replace_images() {
        let root = crate::storage::test_fixture_root().join(format!(
            "media-pack-test-{}",
            crate::networking::room::random_id()
        ));
        let personal = root.join("DataCampfire/Media");
        let mut picker = ChatMediaPicker::new(personal.clone());
        picker.reload(MediaKind::Emoji);
        assert_eq!(picker.entries.len(), 41);
        picker.reload(MediaKind::Sticker);
        assert_eq!(picker.entries.len(), 120);
        assert_eq!(picker.packs.len(), 5);
        let original = picker
            .entries
            .iter()
            .find(|entry| entry.pack == "Костёр")
            .unwrap();
        let original_name = original.name.clone();
        let original_png = original.png().unwrap().into_owned();
        assert!(ChatMedia::from_png(MediaKind::Sticker, &original_name, &original_png).is_some());

        let personal_pack = personal.join("Stickers/Радость");
        let replacement_pack = personal.join("Stickers/Костёр");
        fs::create_dir_all(&personal_pack).unwrap();
        fs::create_dir_all(&replacement_pack).unwrap();
        fs::write(personal_pack.join("Искра.png"), &original_png).unwrap();
        fs::write(
            replacement_pack.join(format!("{original_name}.png")),
            &original_png,
        )
        .unwrap();
        picker.reload(MediaKind::Sticker);
        assert_eq!(picker.entries.len(), 121);
        assert!(picker.packs.iter().any(|pack| pack == "Радость"));
        let replacement = picker
            .entries
            .iter()
            .find(|entry| entry.pack == "Костёр" && entry.name == original_name)
            .unwrap();
        assert!(matches!(replacement.source, PackEntrySource::Personal(_)));
        assert_eq!(replacement.png().unwrap().as_ref(), original_png);
        fs::remove_dir_all(root).unwrap();
    }
}
