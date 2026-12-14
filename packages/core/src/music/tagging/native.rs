//! Native tag edits. Reduced scan evidence is never saved or converted to a tag.
use super::{
    dsd, failure,
    fields::{self, Expected},
    io::CheckedFile,
    MusicTagChange,
};
use crate::Result;
use lofty::{
    ape::{ApeFile, ApeItem, ApeTag},
    config::{apply_global_options, GlobalOptions, ParseOptions, ParsingMode, WriteOptions},
    file::{AudioFile, FileType},
    flac::FlacFile,
    id3::v2::{
        Frame, FrameId, Id3v2Tag, Id3v2Version, KeyValueFrame, TextInformationFrame,
        TimestampFrame, UniqueFileIdentifierFrame,
    },
    iff::{aiff::AiffFile, wav::WavFile},
    mp4::{Atom, AtomData, AtomIdent, Ilst, Mp4Codec, Mp4File},
    mpeg::MpegFile,
    ogg::{tag::VorbisComments, OggPictureStorage, OpusFile, VorbisFile},
    picture::{Picture, PictureType},
    probe::Probe,
    tag::{Accessor, ItemValue, Tag, TagExt},
    TextEncoding,
};
use std::{
    borrow::Cow,
    collections::BTreeMap,
    fs,
    io::{Cursor, Read, Seek, Write},
    path::Path,
    sync::atomic::AtomicBool,
};

pub(super) enum Native {
    Flac(FlacFile),
    Mp3(Box<MpegFile>),
    Iff(Id3v2Tag),
    Dsd(Id3v2Tag),
    Ape(ApeTag),
    Mp4(Mp4File),
    Vorbis(VorbisFile),
    Opus(OpusFile),
}

fn parser_error(_: impl std::error::Error) -> crate::AppError {
    failure("music_tagging_format")
}
fn frame_id(value: &str) -> FrameId<'static> {
    FrameId::Valid(Cow::Owned(value.into()))
}
fn values(text: &str) -> Vec<String> {
    text.split('\0')
        .filter(|v| !v.is_empty())
        .map(str::to_string)
        .collect()
}

impl Native {
    pub fn read(path: &Path, flag: &AtomicBool) -> Result<Self> {
        apply_global_options(
            GlobalOptions::new()
                .allocation_limit(16 * 1024 * 1024)
                .use_custom_resolvers(false)
                .preserve_format_specific_items(true),
        );
        let mut input = CheckedFile::new(fs::File::open(path)?, flag)?;
        let mut magic = [0; 4];
        input.read_exact(&mut magic)?;
        input.rewind()?;
        let kind = if matches!(&magic, b"DSD " | b"FRM8") {
            None
        } else {
            let kind = Probe::new(&mut input)
                .guess_file_type()
                .map_err(|_| failure("music_tagging_format"))?
                .file_type()
                .ok_or_else(|| failure("music_tagging_format"))?;
            input.rewind()?;
            Some(kind)
        };
        let mut options = ParseOptions::new()
            .read_cover_art(true)
            .implicit_conversions(false)
            .parsing_mode(ParsingMode::Strict)
            .max_junk_bytes(0);
        let native = match kind {
            None => Self::Dsd(dsd::read(&mut input, options)?),
            Some(FileType::Flac) => {
                Self::Flac(FlacFile::read_from(&mut input, options).map_err(parser_error)?)
            }
            Some(FileType::Mpeg) => {
                let mut header = [0; 4];
                input.read_exact(&mut header)?;
                input.rewind()?;
                let options = if &header[..3] == b"ID3" && header[3] == 3 {
                    options.implicit_conversions(true)
                } else {
                    options
                };
                Self::Mp3(Box::new(
                    MpegFile::read_from(&mut input, options).map_err(parser_error)?,
                ))
            }
            Some(FileType::Mp4) => {
                Self::Mp4(Mp4File::read_from(&mut input, options).map_err(parser_error)?)
            }
            Some(FileType::Wav) => Self::Iff(
                WavFile::read_from(&mut input, options)
                    .map_err(parser_error)?
                    .id3v2()
                    .cloned()
                    .unwrap_or_default(),
            ),
            Some(FileType::Aiff) => Self::Iff(
                AiffFile::read_from(&mut input, options)
                    .map_err(parser_error)?
                    .id3v2()
                    .cloned()
                    .unwrap_or_default(),
            ),
            Some(FileType::Ape) => Self::Ape(
                ApeFile::read_from(&mut input, options)
                    .map_err(parser_error)?
                    .ape()
                    .cloned()
                    .unwrap_or_default(),
            ),
            Some(FileType::Vorbis) => {
                Self::Vorbis(VorbisFile::read_from(&mut input, options).map_err(parser_error)?)
            }
            Some(FileType::Opus) => {
                Self::Opus(OpusFile::read_from(&mut input, options).map_err(parser_error)?)
            }
            _ => return Err(failure("music_tagging_format")),
        };
        input.check()?;
        if let Self::Flac(file) = &native {
            if file.id3v2().is_some() {
                return Err(failure("music_tagging_legacy"));
            }
        }
        if let Some(tag) = native.id3() {
            if !matches!(tag.original_version(), Id3v2Version::V3 | Id3v2Version::V4)
                || (matches!(native, Self::Iff(_)) && tag.original_version() != Id3v2Version::V4)
                || tag.flags().unsynchronisation
                || tag.into_iter().any(|frame| {
                    let flags = frame.flags();
                    (flags.read_only && tag.original_version() != Id3v2Version::V3)
                        || flags.compression
                        || flags.encryption.is_some()
                        || flags.grouping_identity.is_some()
                        || flags.unsynchronisation
                        || matches!(frame.id(), FrameId::Outdated(_))
                })
            {
                return Err(failure("music_tagging_legacy"));
            }
        }
        if let Self::Mp4(file) = &native {
            if !matches!(
                file.properties().codec(),
                Some(Mp4Codec::AAC | Mp4Codec::ALAC)
            ) {
                return Err(failure("music_tagging_format"));
            }
        }
        Ok(native)
    }

    fn id3(&self) -> Option<&Id3v2Tag> {
        match self {
            Self::Mp3(file) => file.id3v2(),
            Self::Iff(tag) | Self::Dsd(tag) => Some(tag),
            _ => None,
        }
    }

    pub fn fields(&self) -> BTreeMap<String, Vec<String>> {
        fields::FIELDS
            .iter()
            .filter_map(|field| {
                let values = match self {
                    Self::Flac(file) => file
                        .vorbis_comments()
                        .map(|tag| vorbis_values(tag, field))
                        .unwrap_or_default(),
                    Self::Mp3(file) => file
                        .id3v2()
                        .map(|tag| id3_values(tag, field))
                        .unwrap_or_default(),
                    Self::Iff(tag) | Self::Dsd(tag) => id3_values(tag, field),
                    Self::Ape(tag) => ape_values(tag, field),
                    Self::Mp4(file) => file
                        .ilst()
                        .map(|tag| mp4_values(tag, field))
                        .unwrap_or_default(),
                    Self::Vorbis(file) => vorbis_values(file.vorbis_comments(), field),
                    Self::Opus(file) => vorbis_values(file.vorbis_comments(), field),
                };
                if values.is_empty() {
                    None
                } else {
                    Some((field.to_string(), values))
                }
            })
            .collect()
    }

    pub fn pictures(&self) -> Vec<Picture> {
        match self {
            Self::Flac(file) => file
                .pictures()
                .iter()
                .map(|(p, _)| p.clone())
                .chain(
                    file.vorbis_comments()
                        .into_iter()
                        .flat_map(|t| t.pictures().iter().map(|(p, _)| p.clone())),
                )
                .collect(),
            Self::Mp3(_) | Self::Iff(_) | Self::Dsd(_) => self
                .id3()
                .into_iter()
                .flat_map(|t| t.into_iter())
                .filter_map(|f| {
                    if let Frame::Picture(p) = f {
                        Some(p.picture.as_ref().clone())
                    } else {
                        None
                    }
                })
                .collect(),
            Self::Ape(tag) => Tag::from(tag.clone()).pictures().to_vec(),
            Self::Mp4(file) => file
                .ilst()
                .and_then(Ilst::pictures)
                .map(|p| p.cloned().collect())
                .unwrap_or_default(),
            Self::Vorbis(file) => file
                .vorbis_comments()
                .pictures()
                .iter()
                .map(|(p, _)| p.clone())
                .collect(),
            Self::Opus(file) => file
                .vorbis_comments()
                .pictures()
                .iter()
                .map(|(p, _)| p.clone())
                .collect(),
        }
    }

    /// Stable native representations of every item outside the explicit diff.
    /// This is checked after rereading the encoded stage before publication.
    pub fn preserved(&self, changes: &[MusicTagChange], cover: bool) -> Vec<String> {
        let mut touched: Vec<_> = changes.iter().map(|c| c.field.as_str()).collect();
        for (number, total) in [
            ("track_number", "track_total"),
            ("disc_number", "disc_total"),
        ] {
            if touched.contains(&number) || touched.contains(&total) {
                if !touched.contains(&number) {
                    touched.push(number);
                }
                if !touched.contains(&total) {
                    touched.push(total);
                }
            }
        }
        let mut items = match self {
            Self::Flac(file) => file
                .vorbis_comments()
                .map(|tag| {
                    let mut entries: Vec<_> = tag
                        .items()
                        .filter(|(key, _)| {
                            !touched.iter().any(|f| {
                                fields::aliases(f)
                                    .iter()
                                    .any(|alias| key.eq_ignore_ascii_case(alias))
                            })
                        })
                        .map(|(k, v)| format!("{}={v}", k.to_uppercase()))
                        .collect();
                    if !tag.vendor().is_empty() {
                        entries.push(format!("vendor:{}", tag.vendor()));
                    }
                    entries
                })
                .unwrap_or_default(),
            Self::Mp3(_) | Self::Iff(_) | Self::Dsd(_) => self
                .id3()
                .map(|tag| {
                    tag.into_iter()
                        .filter(|frame| {
                            !(cover && matches!(frame, Frame::Picture(_)))
                                && !touched.iter().any(|field| id3_matches(frame, field))
                                && !(tag.original_version() == Id3v2Version::V3
                                    && matches!(frame.id().as_str(), "TIPL" | "IPLS")
                                    && touched.iter().any(|field| {
                                        matches!(
                                            *field,
                                            "performers"
                                                | "composers"
                                                | "conductors"
                                                | "orchestras"
                                        )
                                    }))
                        })
                        .map(|frame| format!("{frame:?}"))
                        .collect()
                })
                .unwrap_or_default(),
            Self::Mp4(file) => file
                .ilst()
                .map(|tag| {
                    tag.into_iter()
                        .filter(|atom| {
                            !(cover && atom.ident() == &AtomIdent::Fourcc(*b"covr"))
                                && !touched
                                    .iter()
                                    .any(|field| atom.ident() == &mp4_ident(field))
                        })
                        .map(|atom| format!("{atom:?}"))
                        .collect()
                })
                .unwrap_or_default(),
            Self::Vorbis(file) => vorbis_preserved(file.vorbis_comments(), &touched, cover),
            Self::Opus(file) => vorbis_preserved(file.vorbis_comments(), &touched, cover),
            Self::Ape(tag) => tag
                .into_iter()
                .filter(|item| {
                    !(cover && is_ape_cover(item.key()))
                        && !touched
                            .iter()
                            .any(|field| ape_key_matches(item.key(), field))
                })
                .map(|item| format!("{item:?}"))
                .collect(),
        };
        if !cover {
            use sha2::{Digest, Sha256};
            items.extend(
                self.pictures()
                    .iter()
                    .map(|p| format!("picture:{p:?}:{}", hex::encode(Sha256::digest(p.data())))),
            );
            if let Self::Flac(file) = self {
                items.extend(
                    file.pictures()
                        .iter()
                        .map(|(_, info)| format!("picture-info:{info:?}")),
                );
            }
        }
        items.sort();
        items
    }

    pub fn apply(
        &mut self,
        changes: &[MusicTagChange],
        expected: &Expected,
        cover: Option<&[u8]>,
    ) -> Result<()> {
        match self {
            Self::Flac(file) => {
                if file.vorbis_comments().is_none() {
                    file.set_vorbis_comments(VorbisComments::new());
                }
                let tag = file
                    .vorbis_comments_mut()
                    .ok_or_else(|| failure("music_tagging_format"))?;
                apply_vorbis(tag, changes)?;
                if let Some(bytes) = cover {
                    drop(file.remove_pictures());
                    if let Some(tag) = file.vorbis_comments_mut() {
                        drop(tag.remove_pictures());
                    }
                    file.insert_picture(picture(bytes)?, None)
                        .map_err(parser_error)?;
                }
            }
            Self::Mp3(file) => {
                if file.id3v2().is_none() {
                    file.set_id3v2(Id3v2Tag::new());
                }
                let tag = file
                    .id3v2_mut()
                    .ok_or_else(|| failure("music_tagging_format"))?;
                apply_id3(tag, changes, cover, expected)?;
            }
            Self::Iff(tag) | Self::Dsd(tag) => apply_id3(tag, changes, cover, expected)?,
            Self::Ape(tag) => apply_ape(tag, changes, cover, expected)?,
            Self::Mp4(file) => {
                if file.ilst().is_none() {
                    file.set_ilst(Ilst::new());
                }
                let tag = file
                    .ilst_mut()
                    .ok_or_else(|| failure("music_tagging_format"))?;
                for change in changes {
                    let number = || -> Result<u32> {
                        let n = change.after[0]
                            .parse()
                            .map_err(|_| failure("music_tagging_metadata"))?;
                        if !(1..=65535).contains(&n) {
                            return Err(failure("music_tagging_metadata"));
                        }
                        Ok(n)
                    };
                    match change.field.as_str() {
                        "track_number" => tag.set_track(number()?),
                        "track_total" => tag.set_track_total(number()?),
                        "disc_number" => tag.set_disk(number()?),
                        "disc_total" => tag.set_disk_total(number()?),
                        _ => {
                            tag.replace_atom(
                                Atom::from_collection(
                                    mp4_ident(&change.field),
                                    change.after.iter().cloned().map(AtomData::UTF8).collect(),
                                )
                                .ok_or_else(|| failure("music_tagging_metadata"))?,
                            );
                        }
                    }
                }
                if let Some(bytes) = cover {
                    tag.remove_pictures();
                    tag.insert_picture(picture(bytes)?);
                }
            }
            Self::Vorbis(file) => {
                let tag = file.vorbis_comments_mut();
                apply_vorbis(tag, changes)?;
                if let Some(bytes) = cover {
                    drop(tag.remove_pictures());
                    tag.insert_picture(picture(bytes)?, None)
                        .map_err(parser_error)?;
                }
            }
            Self::Opus(file) => {
                let tag = file.vorbis_comments_mut();
                apply_vorbis(tag, changes)?;
                if let Some(bytes) = cover {
                    drop(tag.remove_pictures());
                    tag.insert_picture(picture(bytes)?, None)
                        .map_err(parser_error)?;
                }
            }
        }
        Ok(())
    }

    pub fn save(
        &self,
        path: &Path,
        flag: &AtomicBool,
        stage_identity: &crate::music::organization::journal::FileIdentity,
        forbidden: &crate::music::organization::journal::FileIdentity,
        changes: &[MusicTagChange],
        cover_changed: bool,
    ) -> Result<()> {
        let mut options = WriteOptions::new()
            .remove_others(false)
            .respect_read_only(true);
        options.lossy_text_encoding(false);
        let metadata = fs::symlink_metadata(path)?;
        if crate::library::is_link(&metadata) || !metadata.is_file() {
            return Err(failure("music_tagging_journal"));
        }
        let mut output = CheckedFile::new(
            fs::OpenOptions::new().read(true).write(true).open(path)?,
            flag,
        )?;
        let opened = crate::music::organization::journal::identity_for_file(&output.inner)?;
        if &opened != stage_identity || &opened == forbidden {
            return Err(failure("music_tagging_journal"));
        }
        if let Self::Dsd(tag) = self {
            dsd::save(&mut output, tag, options, changes, cover_changed)?;
            output.check()?;
            output.inner.sync_all()?;
            return Ok(());
        }
        if let Self::Mp3(file) = self {
            if let Some(tag) = file
                .id3v2()
                .filter(|tag| tag.original_version() == Id3v2Version::V3)
            {
                let mut original = Vec::new();
                output.read_to_end(&mut original)?;
                let rewritten = super::id3::rewrite_v23(&original, tag, changes, cover_changed)?;
                output.rewind()?;
                lofty::io::Truncate::truncate(&mut output, 0)?;
                output.write_all(&rewritten)?;
                output.inner.sync_all()?;
                return Ok(());
            }
        }
        match self {
            Self::Flac(file) => file.save_to(&mut output, options),
            // Save only the edited native primary tag; legacy tags remain byte-for-byte.
            Self::Mp3(file) => file
                .id3v2()
                .ok_or_else(|| failure("music_tagging_format"))?
                .save_to(&mut output, options),
            Self::Iff(tag) => tag.save_to(&mut output, options),
            Self::Dsd(_) => unreachable!(),
            Self::Ape(tag) => tag.save_to(&mut output, options),
            Self::Mp4(file) => file
                .ilst()
                .ok_or_else(|| failure("music_tagging_format"))?
                .save_to(&mut output, options),
            Self::Vorbis(file) => file.save_to(&mut output, options.preferred_padding(0)),
            Self::Opus(file) => file.save_to(&mut output, options.preferred_padding(0)),
        }
        .map_err(parser_error)?;
        output.check()?;
        output.inner.sync_all()?;
        Ok(())
    }
}

fn ape_key_matches(key: &str, field: &str) -> bool {
    match field {
        "track_number" | "track_total" => key.eq_ignore_ascii_case("TRACK"),
        "disc_number" | "disc_total" => key.eq_ignore_ascii_case("DISC"),
        _ => fields::aliases(field)
            .iter()
            .any(|alias| key.eq_ignore_ascii_case(alias)),
    }
}

fn ape_values(tag: &ApeTag, field: &str) -> Vec<String> {
    tag.into_iter()
        .filter(|item| ape_key_matches(item.key(), field))
        .filter_map(|item| item.text_values())
        .flatten()
        .filter_map(|value| match field {
            "track_number" | "disc_number" => Some(value.split('/').next().unwrap_or(value)),
            "track_total" | "disc_total" => value.split_once('/').map(|(_, total)| total),
            _ => Some(value),
        })
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
        .collect()
}

fn is_ape_cover(key: &str) -> bool {
    key.get(..11)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("cover art ("))
}

fn apply_ape(
    tag: &mut ApeTag,
    changes: &[MusicTagChange],
    cover: Option<&[u8]>,
    expected: &Expected,
) -> Result<()> {
    if tag.read_only {
        return Err(failure("music_tagging_legacy"));
    }
    for change in changes {
        let field = change.field.as_str();
        let (key, value) = if let Some((key, number, total)) = match field {
            "track_number" | "track_total" => Some(("Track", "track_number", "track_total")),
            "disc_number" | "disc_total" => Some(("Disc", "disc_number", "disc_total")),
            _ => None,
        } {
            let value = |name: &str| {
                changes
                    .iter()
                    .find(|change| change.field == name)
                    .and_then(|change| change.after.first().cloned())
                    .or_else(|| ape_values(tag, name).into_iter().next())
                    .or_else(|| {
                        expected
                            .fields
                            .get(name)
                            .and_then(|values| values.first().cloned())
                    })
            };
            let number = value(number).ok_or_else(|| failure("music_tagging_metadata"))?;
            let combined =
                value(total).map_or_else(|| number.clone(), |total| format!("{number}/{total}"));
            (key, combined)
        } else {
            let key = *fields::aliases(field)
                .first()
                .ok_or_else(|| failure("music_tagging_metadata"))?;
            (key, change.after.join("\0"))
        };
        let keys = (&*tag)
            .into_iter()
            .filter(|item| ape_key_matches(item.key(), field))
            .map(|item| {
                if item.read_only {
                    Err(failure("music_tagging_legacy"))
                } else {
                    Ok(item.key().to_owned())
                }
            })
            .collect::<Result<Vec<_>>>()?;
        for key in keys {
            tag.remove(&key);
        }
        tag.insert(ApeItem::new(key.into(), ItemValue::Text(value)).map_err(parser_error)?);
    }
    if let Some(bytes) = cover {
        let keys = (&*tag)
            .into_iter()
            .filter(|item| is_ape_cover(item.key()))
            .map(|item| {
                if item.read_only {
                    Err(failure("music_tagging_legacy"))
                } else {
                    Ok(item.key().to_owned())
                }
            })
            .collect::<Result<Vec<_>>>()?;
        for key in keys {
            tag.remove(&key);
        }
        let artwork = picture(bytes)?;
        let name: &[u8] = if artwork.mime_type() == Some(&lofty::picture::MimeType::Png) {
            b"cover.png\0"
        } else {
            b"cover.jpg\0"
        };
        let value = [name, artwork.data()].concat();
        tag.insert(
            ApeItem::new("Cover Art (Front)".into(), ItemValue::Binary(value))
                .map_err(parser_error)?,
        );
    }
    Ok(())
}

fn apply_id3(
    tag: &mut Id3v2Tag,
    changes: &[MusicTagChange],
    cover: Option<&[u8]>,
    expected: &Expected,
) -> Result<()> {
    for change in changes {
        write_id3(tag, change, expected)?;
    }
    if let Some(bytes) = cover {
        tag.retain(|frame| !matches!(frame, Frame::Picture(_)));
        tag.insert_picture(picture(bytes)?);
    }
    Ok(())
}

fn picture(bytes: &[u8]) -> Result<Picture> {
    let mut picture = Picture::from_reader(&mut Cursor::new(bytes)).map_err(parser_error)?;
    picture.set_pic_type(PictureType::CoverFront);
    Ok(picture)
}

fn apply_vorbis(tag: &mut VorbisComments, changes: &[MusicTagChange]) -> Result<()> {
    // Preserve embedded fractions while changing either half of a position.
    for (number, total) in [
        ("track_number", "track_total"),
        ("disc_number", "disc_total"),
    ] {
        if changes
            .iter()
            .any(|change| change.field == number || change.field == total)
        {
            let current_number = vorbis_values(tag, number);
            let current_total = vorbis_values(tag, total);
            for field in [number, total] {
                for alias in fields::aliases(field) {
                    drop(tag.remove(alias));
                }
            }
            for (field, old) in [(number, current_number), (total, current_total)] {
                let value = changes
                    .iter()
                    .find(|change| change.field == field)
                    .map(|change| change.after.clone())
                    .unwrap_or(old);
                for value in value {
                    tag.push(fields::aliases(field)[0].into(), value);
                }
            }
        }
    }
    for change in changes.iter().filter(|change| {
        !matches!(
            change.field.as_str(),
            "track_number" | "track_total" | "disc_number" | "disc_total"
        )
    }) {
        for alias in fields::aliases(&change.field) {
            drop(tag.remove(alias));
        }
        for value in &change.after {
            tag.push(fields::aliases(&change.field)[0].into(), value.clone());
        }
    }
    Ok(())
}

fn vorbis_preserved(tag: &VorbisComments, touched: &[&str], cover: bool) -> Vec<String> {
    let mut items: Vec<_> = tag
        .items()
        .filter(|(key, _)| {
            !touched.iter().any(|field| {
                fields::aliases(field)
                    .iter()
                    .any(|alias| key.eq_ignore_ascii_case(alias))
            })
        })
        .map(|(key, value)| format!("{}={value}", key.to_uppercase()))
        .collect();
    if !tag.vendor().is_empty() {
        items.push(format!("vendor:{}", tag.vendor()));
    }
    if !cover {
        use sha2::{Digest, Sha256};
        items.extend(tag.pictures().iter().map(|(picture, info)| {
            format!(
                "picture:{picture:?}:{}:{info:?}",
                hex::encode(Sha256::digest(picture.data()))
            )
        }));
    }
    items
}

fn vorbis_values(tag: &VorbisComments, field: &str) -> Vec<String> {
    let mut values: Vec<_> = tag
        .items()
        .filter(|(key, _)| {
            fields::aliases(field)
                .iter()
                .any(|a| key.eq_ignore_ascii_case(a))
        })
        .map(|(_, v)| v.to_string())
        .collect();
    match field {
        "track_number" | "disc_number" => {
            for value in &mut values {
                if let Some((number, _)) = value.split_once('/') {
                    *value = number.to_string();
                }
            }
        }
        "track_total" | "disc_total" => {
            let key = if field == "track_total" {
                "TRACKNUMBER"
            } else {
                "DISCNUMBER"
            };
            values.extend(
                tag.get_all(key)
                    .filter_map(|v| v.split_once('/').map(|(_, total)| total.to_string())),
            );
        }
        _ => {}
    }
    values.sort();
    values.dedup();
    values
}

fn id3_name(field: &str) -> &'static str {
    match field {
        "title" => "TIT2",
        "artists" => "TPE1",
        "album" => "TALB",
        "album_artists" => "TPE2",
        "date" => "TDRC",
        "original_date" => "TDOR",
        "track_number" | "track_total" => "TRCK",
        "disc_number" | "disc_total" => "TPOS",
        "isrcs" => "TSRC",
        "composers" => "TCOM",
        "conductors" => "TPE3",
        "performers" => "TMCL",
        _ => "TXXX",
    }
}
fn id3_description(field: &str) -> &'static str {
    match field {
        "musicbrainz_release_id" => "MusicBrainz Album Id",
        "musicbrainz_release_group_id" => "MusicBrainz Release Group Id",
        "musicbrainz_release_track_id" => "MusicBrainz Release Track Id",
        "orchestras" => "ORCHESTRA",
        _ => "",
    }
}
fn id3_matches(frame: &Frame<'_>, field: &str) -> bool {
    if let Frame::UserText(frame) = frame {
        if matches!(
            (field, frame.description.to_uppercase().as_str()),
            ("date", "DATE" | "YEAR")
                | ("original_date", "ORIGINALDATE" | "ORIGINALYEAR")
                | ("performers", "PERFORMER")
        ) {
            return true;
        }
    }
    if field == "musicbrainz_recording_id" {
        return matches!(frame, Frame::UniqueFileIdentifier(f) if f.owner == "http://musicbrainz.org");
    }
    if id3_name(field) == "TXXX" {
        return matches!(frame,Frame::UserText(f) if f.description.eq_ignore_ascii_case(id3_description(field)) || (field == "orchestras" && f.description.eq_ignore_ascii_case("ENSEMBLE")));
    }
    frame.id().as_str() == id3_name(field)
}
fn id3_values(tag: &Id3v2Tag, field: &str) -> Vec<String> {
    if tag.original_version() == Id3v2Version::V3 {
        let mirror = match field {
            "date" => Some("DATE"),
            "original_date" => Some("ORIGINALDATE"),
            "performers" => Some("PERFORMER"),
            _ => None,
        };
        if let Some(value) = mirror.and_then(|key| {
            tag.into_iter().find_map(|frame| {
                if let Frame::UserText(frame) = frame {
                    frame
                        .description
                        .eq_ignore_ascii_case(key)
                        .then_some(frame.content.as_ref())
                } else {
                    None
                }
            })
        }) {
            return values(value);
        }
    }
    let mut output = Vec::new();
    for frame in tag.into_iter().filter(|f| id3_matches(f, field)) {
        match frame {
            Frame::Text(f) => output.extend(values(&f.value)),
            Frame::Timestamp(f) => output.push(f.timestamp.to_string()),
            Frame::UserText(f) => output.extend(values(&f.content)),
            Frame::UniqueFileIdentifier(f) => {
                if let Ok(v) = std::str::from_utf8(&f.identifier) {
                    output.push(v.into());
                }
            }
            Frame::KeyValue(f) => output.extend(f.key_value_pairs.iter().map(|(role, name)| {
                if role == "performer" {
                    name.to_string()
                } else {
                    format!("{name} ({role})")
                }
            })),
            _ => {}
        }
    }
    if matches!(
        field,
        "track_number" | "disc_number" | "track_total" | "disc_total"
    ) {
        output = output
            .into_iter()
            .filter_map(|v| {
                if field.ends_with("total") {
                    v.split_once('/').map(|(_, b)| b.to_string())
                } else {
                    Some(v.split('/').next().unwrap_or_default().to_string())
                }
            })
            .collect();
    }
    output
}

fn write_id3(tag: &mut Id3v2Tag, change: &MusicTagChange, expected: &Expected) -> Result<()> {
    let field = change.field.as_str();
    if matches!(
        field,
        "track_number" | "track_total" | "disc_number" | "disc_total"
    ) {
        let (number, total) = if field.starts_with("track") {
            ("track_number", "track_total")
        } else {
            ("disc_number", "disc_total")
        };
        let mut n = id3_values(tag, number).first().cloned().unwrap_or_default();
        let mut t = id3_values(tag, total).first().cloned().unwrap_or_default();
        if field == number {
            n = change.after[0].clone();
        } else {
            t = change.after[0].clone();
        }
        let value = if t.is_empty() { n } else { format!("{n}/{t}") };
        tag.retain(|f| !id3_matches(f, field));
        tag.insert(Frame::Text(TextInformationFrame::new(
            frame_id(id3_name(field)),
            TextEncoding::UTF8,
            value,
        )));
    } else if field == "musicbrainz_recording_id" {
        tag.retain(|f| !id3_matches(f, field));
        tag.insert(Frame::UniqueFileIdentifier(UniqueFileIdentifierFrame::new(
            "http://musicbrainz.org",
            change.after[0].as_bytes().to_vec(),
        )));
    } else if id3_name(field) == "TXXX" {
        tag.retain(|f| !id3_matches(f, field));
        tag.insert_user_text(id3_description(field).into(), change.after.join("\0"));
    } else if field == "performers" {
        tag.retain(|f| !id3_matches(f, field));
        // TMCL is the performance role frame. TIPL producer/engineer pairs are untouched.
        let pairs = expected
            .performers
            .iter()
            .map(|(role, name)| (Cow::Owned(role.clone()), Cow::Owned(name.clone())))
            .collect::<Vec<_>>();
        tag.insert(Frame::KeyValue(KeyValueFrame::new(
            frame_id("TMCL"),
            TextEncoding::UTF8,
            pairs,
        )));
    } else if matches!(field, "date" | "original_date") {
        tag.retain(|f| !id3_matches(f, field));
        let date = change.after[0]
            .parse()
            .map_err(|_| failure("music_tagging_metadata"))?;
        tag.insert(Frame::Timestamp(TimestampFrame::new(
            frame_id(id3_name(field)),
            TextEncoding::UTF8,
            date,
        )));
    } else {
        tag.retain(|f| !id3_matches(f, field));
        tag.insert(Frame::Text(TextInformationFrame::new(
            frame_id(id3_name(field)),
            TextEncoding::UTF8,
            change.after.join("\0"),
        )));
    }
    if tag.original_version() == Id3v2Version::V3 {
        let mirror = match field {
            "date" => Some("DATE"),
            "original_date" => Some("ORIGINALDATE"),
            "performers" => Some("PERFORMER"),
            _ => None,
        };
        if let Some(mirror) = mirror {
            tag.insert_user_text(mirror.into(), change.after.join("\0"));
        }
    }
    Ok(())
}

pub(super) fn mp4_ident(field: &str) -> AtomIdent<'static> {
    let fourcc = match field {
        "title" => Some(*b"\xa9nam"),
        "artists" => Some(*b"\xa9ART"),
        "album" => Some(*b"\xa9alb"),
        "album_artists" => Some(*b"aART"),
        "date" => Some(*b"\xa9day"),
        "composers" => Some(*b"\xa9wrt"),
        "track_number" | "track_total" => Some(*b"trkn"),
        "disc_number" | "disc_total" => Some(*b"disk"),
        _ => None,
    };
    if let Some(value) = fourcc {
        return AtomIdent::Fourcc(value);
    }
    let name = match field {
        "musicbrainz_recording_id" => "MusicBrainz Track Id",
        "musicbrainz_release_id" => "MusicBrainz Album Id",
        "musicbrainz_release_group_id" => "MusicBrainz Release Group Id",
        "musicbrainz_release_track_id" => "MusicBrainz Release Track Id",
        "original_date" => "ORIGINALDATE",
        "isrcs" => "ISRC",
        "conductors" => "CONDUCTOR",
        "orchestras" => "ORCHESTRA",
        "performers" => "PERFORMER",
        _ => "",
    };
    AtomIdent::Freeform {
        mean: Cow::Borrowed("com.apple.iTunes"),
        name: Cow::Borrowed(name),
    }
}
fn mp4_values(tag: &Ilst, field: &str) -> Vec<String> {
    let position = match field {
        "track_number" => tag.track(),
        "track_total" => tag.track_total(),
        "disc_number" => tag.disk(),
        "disc_total" => tag.disk_total(),
        _ => None,
    };
    if matches!(
        field,
        "track_number" | "track_total" | "disc_number" | "disc_total"
    ) {
        return position
            .filter(|n| *n > 0)
            .map(|n| vec![n.to_string()])
            .unwrap_or_default();
    }
    tag.get(&mp4_ident(field))
        .map(|atom| {
            atom.data()
                .filter_map(|data| {
                    if let AtomData::UTF8(v) | AtomData::UTF16(v) = data {
                        Some(v.clone())
                    } else {
                        None
                    }
                })
                .collect()
        })
        .unwrap_or_default()
}

#[cfg(test)]
#[path = "../../../tests/unit/music/tagging/native.rs"]
mod tests;
