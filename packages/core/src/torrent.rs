//! Validate bounded v1/hybrid/v2 torrent metainfo and hash the original info dictionary bytes.
use crate::{AppError, Result};
use sha1::{Digest, Sha1};
use sha2::Sha256;
use std::{
    collections::{BTreeMap, BTreeSet},
    ops::Range,
};

pub const MAX_TORRENT_BYTES: usize = 4 * 1024 * 1024;
fn invalid() -> AppError {
    AppError::new(
        "torrent_format",
        "The tracker did not return valid v1, hybrid, or pure v2 BitTorrent metainfo.",
    )
}
enum Value<'a> {
    Bytes(&'a [u8]),
    Integer(u64),
    Negative,
    List(Vec<Value<'a>>),
    Dict(BTreeMap<&'a [u8], Value<'a>>),
}
struct Parser<'a> {
    bytes: &'a [u8],
    at: usize,
    nodes: usize,
    info: Option<Range<usize>>,
}
impl<'a> Parser<'a> {
    fn string(&mut self) -> Result<&'a [u8]> {
        let start = self.at;
        while self.bytes.get(self.at).is_some_and(u8::is_ascii_digit) {
            self.at += 1;
        }
        let digits = self.bytes.get(start..self.at).ok_or_else(invalid)?;
        if digits.is_empty()
            || digits.len() > 10
            || digits.len() > 1 && digits[0] == b'0'
            || self.bytes.get(self.at) != Some(&b':')
        {
            return Err(invalid());
        }
        let length = std::str::from_utf8(digits)
            .map_err(|_| invalid())?
            .parse::<usize>()
            .map_err(|_| invalid())?;
        self.at += 1;
        let end = self
            .at
            .checked_add(length)
            .filter(|end| *end <= self.bytes.len())
            .ok_or_else(invalid)?;
        let value = &self.bytes[self.at..end];
        self.at = end;
        Ok(value)
    }
    fn value(&mut self, depth: usize) -> Result<Value<'a>> {
        self.nodes += 1;
        if depth > 32 || self.nodes > 100_000 {
            return Err(invalid());
        }
        match self.bytes.get(self.at) {
            Some(b'i') => {
                self.at += 1;
                let start = self.at;
                // Negative values are permitted in extension dictionaries, but represented opaquely.
                let negative = self.bytes.get(self.at) == Some(&b'-');
                if negative {
                    self.at += 1;
                }
                let digits_start = self.at;
                while self.bytes.get(self.at).is_some_and(u8::is_ascii_digit) {
                    self.at += 1;
                }
                let digits = &self.bytes[digits_start..self.at];
                if digits.is_empty()
                    || digits.len() > 20
                    || digits.len() > 1 && digits[0] == b'0'
                    || negative && digits == b"0"
                    || self.bytes.get(self.at) != Some(&b'e')
                {
                    return Err(invalid());
                }
                let number =
                    std::str::from_utf8(&self.bytes[start..self.at]).map_err(|_| invalid())?;
                self.at += 1;
                if negative {
                    number.parse::<i64>().map_err(|_| invalid())?;
                    Ok(Value::Negative)
                } else {
                    Ok(Value::Integer(number.parse().map_err(|_| invalid())?))
                }
            }
            Some(b'l') => {
                self.at += 1;
                let mut values = Vec::new();
                while self.bytes.get(self.at) != Some(&b'e') {
                    values.push(self.value(depth + 1)?);
                }
                self.at += 1;
                Ok(Value::List(values))
            }
            Some(b'd') => {
                self.at += 1;
                let mut values = BTreeMap::new();
                while self.bytes.get(self.at) != Some(&b'e') {
                    let key = self.string()?;
                    let start = self.at;
                    let value = self.value(depth + 1)?;
                    if depth == 0 && key == b"info" {
                        self.info = Some(start..self.at);
                    }
                    if values.insert(key, value).is_some() {
                        return Err(invalid());
                    }
                }
                self.at += 1;
                Ok(Value::Dict(values))
            }
            Some(b'0'..=b'9') => Ok(Value::Bytes(self.string()?)),
            _ => Err(invalid()),
        }
    }
}
fn bytes<'a>(value: &Value<'a>) -> Result<&'a [u8]> {
    if let Value::Bytes(value) = value {
        Ok(value)
    } else {
        Err(invalid())
    }
}
fn component(value: &Value<'_>) -> Result<()> {
    let value = bytes(value)?;
    if value.is_empty()
        || value == b"."
        || value == b".."
        || value.iter().any(|c| b"\0/\\".contains(c))
    {
        Err(invalid())
    } else {
        Ok(())
    }
}
fn length(value: &Value<'_>) -> Result<u64> {
    if let Value::Integer(number) = value {
        Ok(*number)
    } else {
        Err(invalid())
    }
}

fn meta_version(info: &BTreeMap<&[u8], Value<'_>>) -> Result<Option<u64>> {
    match info.get(&b"meta version"[..]) {
        None => Ok(None),
        Some(Value::Integer(2)) => Ok(Some(2)),
        _ => Err(invalid()),
    }
}
type FileTreeEntry<'a> = (Vec<&'a [u8]>, u64, Option<&'a [u8]>);

fn walk_file_tree<'a>(
    node: &Value<'a>,
    path: &mut Vec<&'a [u8]>,
    files: &mut Vec<FileTreeEntry<'a>>,
) -> Result<()> {
    let Value::Dict(entries) = node else {
        return Err(invalid());
    };
    if let Some(attributes) = entries.get(&b""[..]) {
        let Value::Dict(attributes) = attributes else {
            return Err(invalid());
        };
        if path.is_empty() {
            return Err(invalid());
        }
        let file_length = length(attributes.get(&b"length"[..]).ok_or_else(invalid)?)?;
        let pieces_root = attributes.get(&b"pieces root"[..]).map(bytes).transpose()?;
        match (file_length, pieces_root) {
            (0, None) => {}
            (0, Some(_)) => return Err(invalid()),
            (_, Some(root)) if root.len() == 32 => {}
            _ => return Err(invalid()),
        }
        if files
            .iter()
            .any(|(existing, _, _)| existing.as_slice() == path.as_slice())
        {
            return Err(invalid());
        }
        files.push((path.clone(), file_length, pieces_root));
        return Ok(());
    }
    if entries.is_empty() {
        return Err(invalid());
    }
    for (name, child) in entries {
        component(&Value::Bytes(name))?;
        path.push(name);
        walk_file_tree(child, path, files)?;
        path.pop();
    }
    Ok(())
}
fn validate_v2<'a>(
    root: &BTreeMap<&[u8], Value<'a>>,
    info: &BTreeMap<&[u8], Value<'a>>,
    piece_length: u64,
) -> Result<()> {
    if piece_length < 16_384 || !piece_length.is_power_of_two() {
        return Err(invalid());
    }
    if info.contains_key(&b"length"[..]) || info.contains_key(&b"files"[..]) {
        return Err(invalid());
    }
    let tree = info.get(&b"file tree"[..]).ok_or_else(invalid)?;
    let mut files = Vec::new();
    walk_file_tree(tree, &mut Vec::new(), &mut files)?;
    if files.is_empty() {
        return Err(invalid());
    }
    let paths = files
        .iter()
        .map(|(path, _, _)| path.clone())
        .collect::<Vec<_>>();
    if paths.windows(2).any(|pair| pair[1].starts_with(&pair[0])) {
        return Err(invalid());
    }
    let layers = match root.get(&b"piece layers"[..]) {
        None => None,
        Some(Value::Dict(layers)) => Some(layers),
        _ => return Err(invalid()),
    };
    for (_, file_length, pieces_root) in &files {
        if *file_length <= piece_length {
            continue;
        }
        let root_hash = pieces_root.ok_or_else(invalid)?;
        let layer = layers
            .and_then(|layers| layers.get(root_hash))
            .ok_or_else(invalid)?;
        let layer = bytes(layer)?;
        if layer.len() as u64 != file_length.div_ceil(piece_length).saturating_mul(32)
            || layer.len() % 32 != 0
        {
            return Err(invalid());
        }
    }
    Ok(())
}
fn validate_v1(info: &BTreeMap<&[u8], Value<'_>>, piece_length: u64) -> Result<()> {
    let pieces = bytes(info.get(&b"pieces"[..]).ok_or_else(invalid)?)?;
    if piece_length == 0 || pieces.len() % 20 != 0 {
        return Err(invalid());
    }
    let total = if let Some(files) = info.get(&b"files"[..]) {
        let Value::List(files) = files else {
            return Err(invalid());
        };
        if files.is_empty() || info.contains_key(&b"length"[..]) {
            return Err(invalid());
        }
        let mut total = 0u64;
        let mut paths = BTreeSet::new();
        for file in files {
            let Value::Dict(file) = file else {
                return Err(invalid());
            };
            let Some(Value::List(path)) = file.get(&b"path"[..]) else {
                return Err(invalid());
            };
            if path.is_empty() {
                return Err(invalid());
            }
            for part in path {
                component(part)?;
            }
            if !paths.insert(path.iter().map(bytes).collect::<Result<Vec<_>>>()?) {
                return Err(invalid());
            }
            total = total
                .checked_add(length(file.get(&b"length"[..]).ok_or_else(invalid)?)?)
                .ok_or_else(invalid)?;
        }
        let paths = paths.into_iter().collect::<Vec<_>>();
        if paths.windows(2).any(|pair| pair[1].starts_with(&pair[0])) {
            return Err(invalid());
        }
        total
    } else {
        length(info.get(&b"length"[..]).ok_or_else(invalid)?)?
    };
    if total.div_ceil(piece_length) != pieces.len() as u64 / 20 {
        return Err(invalid());
    }
    Ok(())
}
pub fn info_hash(data: &[u8]) -> Result<String> {
    let (primary, _) = metainfo_hashes(data)?;
    Ok(primary)
}

fn metainfo_hashes(data: &[u8]) -> Result<(String, Option<String>)> {
    if data.len() > MAX_TORRENT_BYTES {
        return Err(invalid());
    }
    let mut parser = Parser {
        bytes: data,
        at: 0,
        nodes: 0,
        info: None,
    };
    let root = parser.value(0)?;
    if parser.at != data.len() {
        return Err(invalid());
    }
    let Value::Dict(root) = root else {
        return Err(invalid());
    };
    let Some(Value::Dict(info)) = root.get(&b"info"[..]) else {
        return Err(invalid());
    };
    component(info.get(&b"name"[..]).ok_or_else(invalid)?)?;
    let piece_length = length(info.get(&b"piece length"[..]).ok_or_else(invalid)?)?;
    let version = meta_version(info)?;
    let has_pieces = info.contains_key(&b"pieces"[..]);
    let has_tree = info.contains_key(&b"file tree"[..]);
    match (version, has_pieces, has_tree) {
        (Some(2), false, true) => validate_v2(&root, info, piece_length)?,
        (_, true, _) => {
            if version == Some(2) && has_tree {
                validate_v2(&root, info, piece_length)?;
            }
            validate_v1(info, piece_length)?;
        }
        _ => return Err(invalid()),
    }
    let range = parser.info.ok_or_else(invalid)?;
    let sha256 =
        (version == Some(2) && has_tree).then(|| hex::encode(Sha256::digest(&data[range.clone()])));
    if let Some(digest) = sha256.as_ref().filter(|_| !has_pieces) {
        // BEP 52: torrent identity may use the truncated SHA-256 digest.
        Ok((digest[..40].to_owned(), sha256))
    } else {
        Ok((hex::encode(Sha1::digest(&data[range])), sha256))
    }
}
pub fn verify(release: &crate::models::Release, data: &[u8]) -> Result<String> {
    let (primary, _) = verified_hashes(release, data)?;
    Ok(primary)
}

pub(crate) fn verified_hashes(
    release: &crate::models::Release,
    data: &[u8],
) -> Result<(String, Option<String>)> {
    let (primary, sha256) = metainfo_hashes(data)?;
    if release.info_hash.as_ref().is_some_and(|expected| {
        !expected.eq_ignore_ascii_case(&primary)
            && sha256.as_ref().is_none_or(|digest| {
                !expected.eq_ignore_ascii_case(digest)
                    && !expected.eq_ignore_ascii_case(&digest[..40])
            })
    }) {
        return Err(AppError::new(
            "torrent_identity",
            "The torrent file does not match the selected release's infohash.",
        ));
    }
    Ok((primary, sha256))
}

pub(crate) fn matches_hash(primary: Option<&str>, sha256: Option<&str>, reported: &str) -> bool {
    primary.is_some_and(|hash| hash.eq_ignore_ascii_case(reported))
        || sha256.is_some_and(|hash| {
            hash.eq_ignore_ascii_case(reported)
                || hash
                    .get(..40)
                    .is_some_and(|short| short.eq_ignore_ascii_case(reported))
        })
}

#[derive(Debug, PartialEq, Eq)]
pub struct TorrentFile {
    pub path: String,
    pub length: u64,
}

/// Enumerate validated v1/v2 paths without ever creating files or exposing tracker URLs.
pub fn files(data: &[u8]) -> Result<Vec<TorrentFile>> {
    info_hash(data)?;
    let Value::Dict(root) = (Parser {
        bytes: data,
        at: 0,
        nodes: 0,
        info: None,
    })
    .value(0)?
    else {
        return Err(invalid());
    };
    let Some(Value::Dict(info)) = root.get(&b"info"[..]) else {
        return Err(invalid());
    };
    let text = |value: &Value<'_>| -> Result<String> {
        component(value)?;
        Ok(std::str::from_utf8(bytes(value)?)
            .map_err(|_| invalid())?
            .into())
    };
    let name = text(
        info.get(&b"name.utf-8"[..])
            .or_else(|| info.get(&b"name"[..]))
            .ok_or_else(invalid)?,
    )?;
    if let Some(tree) = info.get(&b"file tree"[..]) {
        let mut files = Vec::new();
        walk_file_tree(tree, &mut Vec::new(), &mut files)?;
        return files
            .into_iter()
            .map(|(parts, file_length, _)| {
                let parts = parts
                    .into_iter()
                    .map(|part| text(&Value::Bytes(part)))
                    .collect::<Result<Vec<_>>>()?;
                Ok(TorrentFile {
                    path: if parts.len() == 1 {
                        parts[0].clone()
                    } else {
                        parts.join("/")
                    },
                    length: file_length,
                })
            })
            .collect();
    }
    if let Some(Value::List(files)) = info.get(&b"files"[..]) {
        files
            .iter()
            .map(|file| {
                let Value::Dict(file) = file else {
                    return Err(invalid());
                };
                let Some(Value::List(parts)) = file
                    .get(&b"path.utf-8"[..])
                    .or_else(|| file.get(&b"path"[..]))
                else {
                    return Err(invalid());
                };
                if parts.is_empty() {
                    return Err(invalid());
                }
                let parts = parts.iter().map(&text).collect::<Result<Vec<_>>>()?;
                Ok(TorrentFile {
                    path: format!("{name}/{}", parts.join("/")),
                    length: length(file.get(&b"length"[..]).ok_or_else(invalid)?)?,
                })
            })
            .collect()
    } else {
        Ok(vec![TorrentFile {
            path: name,
            length: length(info.get(&b"length"[..]).ok_or_else(invalid)?)?,
        }])
    }
}
