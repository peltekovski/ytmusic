//! Writes artist, title, album and cover in the form each format uses.

use crate::naming::Names;
use crate::settings::Format;
use lofty::config::WriteOptions;
use lofty::picture::{MimeType, Picture, PictureType};
use lofty::prelude::*;
use lofty::tag::{Tag, TagType};
use std::path::Path;

pub fn tag_type(f: Format) -> TagType {
    match f {
        // WAV as well: its own INFO chunk has no covers and no defined text encoding.
        Format::Mp3 | Format::Wav => TagType::Id3v2,
        Format::M4a => TagType::Mp4Ilst,
        Format::Flac => TagType::VorbisComments,
    }
}

pub fn set_names(tag: &mut Tag, n: &Names) {
    tag.set_title(n.title.clone());
    if !n.artist.is_empty() {
        tag.set_artist(n.artist.clone());
    }
    if !n.album.is_empty() {
        tag.set_album(n.album.clone());
    }
}

pub fn jpeg_cover(data: Vec<u8>) -> Picture {
    Picture::unchecked(data).pic_type(PictureType::CoverFront).mime_type(MimeType::Jpeg).build()
}

const ORIGIN: &str = "YTMusic, from ";

/// Notes in the file itself where the sound came from, so that a 320 kbps copy
/// can still be told from a real one years later, also after converting it.
pub fn set_origin(tag: &mut Tag, source: &str) {
    tag.insert_text(ItemKey::EncodedBy, format!("{ORIGIN}{source}"));
}

pub fn origin(file: &Path) -> Option<String> {
    let read = lofty::probe::Probe::open(file).and_then(|p| p.guess_file_type()?.read()).ok()?;
    read.tags().iter().find_map(|t| t.get_string(ItemKey::EncodedBy)?.strip_prefix(ORIGIN).map(String::from))
}

pub fn save(tag: &Tag, file: &Path) -> Result<(), String> {
    if tag.is_empty() {
        return Ok(());
    }
    // ID3 2.3 is the version DJ software and Windows itself read most reliably.
    let options = WriteOptions::default().use_id3v23(true);
    tag.save_to_path(file, options).map_err(|e| format!("The tags could not be written: {e}"))
}
