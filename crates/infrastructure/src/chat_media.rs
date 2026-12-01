//! Embedded assets and portable personal packs for chat.

use base64::{Engine, engine::general_purpose::STANDARD};
use campfire_application::chat::{
    ImagePixels, MediaKind,
    media::{
        ChatMedia, Error, Library, MAX_IMAGE_BYTES, MAX_NAME_CHARACTERS, PackEntry, PackPreview,
        PackSource, Task,
    },
    room_files::ImageLoad,
};
use image::{DynamicImage, ImageFormat, ImageReader, Limits};
use std::{
    borrow::Cow,
    fs::{self, File},
    io::{Cursor, ErrorKind, Read},
    path::{Path, PathBuf},
    sync::Arc,
};

struct BundledEntry {
    kind: MediaKind,
    pack: &'static str,
    name: &'static str,
    png: &'static [u8],
}

const BUNDLED: &[BundledEntry] = &include!(concat!(env!("OUT_DIR"), "/bundled_media.rs"));

pub struct PortableLibrary(PathBuf);

impl PortableLibrary {
    pub fn new(media_directory: PathBuf) -> Self {
        Self(media_directory)
    }

    fn directory(&self, kind: MediaKind) -> PathBuf {
        self.0.join(match kind {
            MediaKind::Emoji => "Emoji",
            MediaKind::Sticker => "Stickers",
        })
    }
}

impl Library for PortableLibrary {
    fn entries(&self, kind: MediaKind) -> Task<Result<Vec<PackEntry>, Error>> {
        let directory = self.directory(kind);
        Box::pin(async move {
            tokio::task::spawn_blocking(move || list(&directory, kind))
                .await
                .map_err(|_| Error::Catalog)?
        })
    }

    fn previews(&self, kind: MediaKind, entries: Vec<PackEntry>) -> Task<Vec<PackPreview>> {
        Box::pin(async move {
            tokio::task::spawn_blocking(move || {
                entries
                    .into_iter()
                    .filter_map(|entry| preview(entry, kind))
                    .collect()
            })
            .await
            .unwrap_or_default()
        })
    }

    fn message_image(&self, media: Arc<ChatMedia>) -> ImageLoad {
        Box::pin(async move {
            tokio::task::spawn_blocking(move || {
                if !media.has_valid_metadata() {
                    return None;
                }
                let png = STANDARD.decode(media.encoded_png()).ok()?;
                let edge = match media.kind() {
                    MediaKind::Emoji => 64,
                    MediaKind::Sticker => 296,
                };
                Some(pixels(decode(&png)?, edge))
            })
            .await
            .ok()
            .flatten()
        })
    }

    fn open_pack_directory(&self, kind: MediaKind) -> Task<Result<(), Error>> {
        let directory = self.directory(kind);
        Box::pin(async move {
            tokio::task::spawn_blocking(move || {
                fs::create_dir_all(&directory)?;
                crate::platform_files::open_directory(&directory)
            })
            .await
            .map_err(|_| Error::Directory)?
            .map_err(|_| Error::Directory)
        })
    }
}

fn list(directory: &Path, kind: MediaKind) -> Result<Vec<PackEntry>, Error> {
    let mut entries = Vec::new();
    match fs::read_dir(directory) {
        Ok(children) => {
            for child in children.flatten() {
                let Ok(file_type) = child.file_type() else {
                    continue;
                };
                if file_type.is_file() {
                    entries.extend(personal(child.path(), None));
                } else if file_type.is_dir()
                    && let Ok(pack) = child.file_name().into_string()
                {
                    for file in fs::read_dir(child.path()).into_iter().flatten().flatten() {
                        if file.file_type().is_ok_and(|file_type| file_type.is_file()) {
                            entries.extend(personal(file.path(), Some(&pack)));
                        }
                    }
                }
            }
        }
        Err(error) if error.kind() == ErrorKind::NotFound => {}
        Err(_) => return Err(Error::Catalog),
    }
    entries.extend(
        BUNDLED
            .iter()
            .filter(|entry| entry.kind == kind)
            .map(|entry| PackEntry {
                pack: Some(entry.pack.to_owned()),
                name: entry.name.to_owned(),
                source: PackSource::Bundled(entry.png),
            }),
    );
    // Keep the first entry for each name so a personal PNG can replace a bundled one.
    entries.sort_by(|left, right| (&left.pack, &left.name).cmp(&(&right.pack, &right.name)));
    entries.dedup_by(|left, right| left.pack == right.pack && left.name == right.name);
    Ok(entries)
}

fn personal(path: PathBuf, pack: Option<&str>) -> Option<PackEntry> {
    if !path.extension()?.eq_ignore_ascii_case("png") {
        return None;
    }
    let name = path.file_stem()?.to_str()?.trim();
    if name.is_empty()
        || name.chars().count() > MAX_NAME_CHARACTERS
        || name.chars().any(char::is_control)
    {
        return None;
    }
    Some(PackEntry {
        pack: pack.map(str::to_owned),
        name: name.to_owned(),
        source: PackSource::Personal(path),
    })
}

fn preview(entry: PackEntry, kind: MediaKind) -> Option<PackPreview> {
    let png = match entry.source {
        PackSource::Bundled(png) => Cow::Borrowed(png),
        PackSource::Personal(path) => {
            let mut png = Vec::new();
            File::open(path)
                .ok()?
                .take((MAX_IMAGE_BYTES + 1) as u64)
                .read_to_end(&mut png)
                .ok()?;
            Cow::Owned(png)
        }
    };
    let image = decode(&png)?;
    let media = ChatMedia::from_encoded_png(kind, entry.name, STANDARD.encode(&png))?;
    Some(PackPreview {
        media: Arc::new(media),
        thumbnail: pixels(image, 112),
    })
}

fn decode(png: &[u8]) -> Option<DynamicImage> {
    if png.len() > MAX_IMAGE_BYTES {
        return None;
    }
    let mut reader = ImageReader::with_format(Cursor::new(png), ImageFormat::Png);
    let mut limits = Limits::default();
    limits.max_image_width = Some(512);
    limits.max_image_height = Some(512);
    limits.max_alloc = Some(4 * 1024 * 1024);
    reader.limits(limits);
    reader.decode().ok()
}

fn pixels(image: DynamicImage, edge: u32) -> ImagePixels {
    let image = if image.width().max(image.height()) > edge {
        image.thumbnail(edge, edge).into_rgba8()
    } else {
        image.into_rgba8()
    };
    ImagePixels {
        width: image.width(),
        height: image.height(),
        rgba: image.into_raw().into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundled_and_personal_packs_keep_the_existing_wire_format() {
        let root = crate::storage::test_fixture_root().join(crate::random_id());
        let mut stickers = list(&root, MediaKind::Sticker).unwrap();
        assert_eq!(stickers.len(), 120);
        assert_eq!(list(&root, MediaKind::Emoji).unwrap().len(), 41);
        let original = stickers.swap_remove(0);
        let pack = original.pack.as_ref().unwrap();
        let PackSource::Bundled(png) = original.source else {
            panic!("first catalog contains only bundled images");
        };
        let pack_dir = root.join(pack);
        fs::create_dir_all(&pack_dir).unwrap();
        fs::write(pack_dir.join(format!("{}.PNG", original.name)), png).unwrap();
        let stickers = list(&root, MediaKind::Sticker).unwrap();
        assert_eq!(stickers.len(), 120);
        let personal = stickers
            .into_iter()
            .find(|entry| entry.pack == original.pack && entry.name == original.name)
            .unwrap();
        assert!(matches!(personal.source, PackSource::Personal(_)));
        let rendered = preview(personal, MediaKind::Sticker).unwrap();
        let json = serde_json::to_value(rendered.media.as_ref()).unwrap();
        assert_eq!(json["kind"], "sticker");
        assert_eq!(json["name"], original.name);
        assert_eq!(json["png"], STANDARD.encode(png));
        assert!(rendered.thumbnail.width.max(rendered.thumbnail.height) <= 112);
        fs::remove_dir_all(root).unwrap();
    }
}
