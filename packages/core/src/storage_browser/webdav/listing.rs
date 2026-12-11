//! Parse bounded DAV multistatus responses without trusting server-supplied paths.
use super::{decoded_segments, error, normalize_path, MAX_ENTRIES, MAX_RESPONSE_BYTES};
use crate::{
    storage_browser::{digest, StorageEntry, StorageEntryKind},
    Result,
};
use quick_xml::{events::Event, Reader};
use serde::Deserialize;
use std::collections::HashSet;
use url::Url;

pub(super) struct Entry {
    pub public: StorageEntry,
    pub etag: Option<String>,
    pub length: Option<u64>,
}

#[derive(Default, Deserialize)]
struct Multistatus {
    #[serde(rename = "response", default)]
    responses: Vec<Response>,
}

#[derive(Deserialize)]
struct Response {
    href: String,
    #[serde(default)]
    status: Option<String>,
    #[serde(rename = "propstat", default)]
    properties: Vec<Propstat>,
}

#[derive(Deserialize)]
struct Propstat {
    prop: Properties,
    status: String,
}

#[derive(Default, Deserialize)]
struct Properties {
    getcontentlength: Option<u64>,
    getlastmodified: Option<String>,
    getetag: Option<String>,
    resourcetype: Option<ResourceType>,
}

#[derive(Default, Deserialize)]
struct ResourceType {
    collection: Option<Collection>,
}

#[derive(Deserialize)]
struct Collection {}

fn invalid() -> crate::AppError {
    error(
        "storage_remote",
        "The WebDAV directory response is invalid or outside the selected directory.",
    )
}

fn success(status: &str) -> bool {
    let mut parts = status.split_ascii_whitespace();
    parts.next().is_some_and(|part| part.starts_with("HTTP/"))
        && parts
            .next()
            .and_then(|part| part.parse::<u16>().ok())
            .is_some_and(|code| (200..300).contains(&code))
}

pub(super) fn parse(body: &[u8], base: &Url, requested: &str, scope: &str) -> Result<Vec<Entry>> {
    if body.len() > MAX_RESPONSE_BYTES {
        return Err(error(
            "storage_remote_limit",
            "The WebDAV directory response is too large.",
        ));
    }
    // Bound nesting before serde builds a tree; reject DTDs and wrong envelopes.
    let mut reader = Reader::from_reader(body);
    let mut depth = 0_u32;
    let mut root_seen = false;
    loop {
        match reader.read_event().map_err(|_| invalid())? {
            Event::Start(event) => {
                if depth == 0 {
                    if root_seen || event.local_name().as_ref() != "multistatus" {
                        return Err(invalid());
                    }
                    root_seen = true;
                }
                depth += 1;
                if depth > 32 {
                    return Err(invalid());
                }
            }
            Event::End(_) => depth = depth.checked_sub(1).ok_or_else(invalid)?,
            Event::Empty(_) if depth == 0 => return Err(invalid()),
            Event::Text(text) if depth == 0 && !text.bytes().all(|b| b.is_ascii_whitespace()) => {
                return Err(invalid())
            }
            Event::GeneralRef(_) if depth == 0 => return Err(invalid()),
            Event::DocType(_) => return Err(invalid()),
            Event::Eof => break,
            _ => {}
        }
    }
    if !root_seen || depth != 0 {
        return Err(invalid());
    }
    let multistatus: Multistatus = quick_xml::de::from_reader(body).map_err(|_| invalid())?;
    if multistatus.responses.len() > MAX_ENTRIES + 1 {
        return Err(error(
            "storage_remote_limit",
            "The WebDAV directory exceeds the file manager limit.",
        ));
    }
    let requested = normalize_path(requested)?;
    let base_parts = decoded_segments(base)?;
    let mut seen = HashSet::new();
    let mut root_seen = false;
    let mut entries = Vec::new();
    // Relative hrefs resolve in the requested collection; confinement remains
    // relative to the configured service root.
    let mut directory_base = base.clone();
    {
        let mut path = directory_base.path_segments_mut().map_err(|_| invalid())?;
        path.clear().extend(base_parts.iter().map(String::as_str));
        path.extend(requested.split('/').filter(|segment| !segment.is_empty()));
        path.push("");
    }
    for response in multistatus.responses {
        if response.href.is_empty() {
            return Err(invalid());
        }
        let url = directory_base.join(&response.href).map_err(|_| invalid())?;
        if url.origin() != base.origin()
            || !url.username().is_empty()
            || url.password().is_some()
            || url.query().is_some()
            || url.fragment().is_some()
        {
            return Err(invalid());
        }
        let parts = decoded_segments(&url)?;
        let relative = parts
            .strip_prefix(base_parts.as_slice())
            .ok_or_else(invalid)?
            .join("/");
        if !seen.insert(relative.clone()) {
            return Err(invalid());
        }
        if relative != requested
            && (relative.is_empty()
                || relative
                    .rsplit_once('/')
                    .map(|(parent, _)| parent)
                    .unwrap_or("")
                    != requested)
        {
            return Err(invalid());
        }
        if response
            .status
            .as_deref()
            .is_some_and(|status| !success(status))
        {
            if relative == requested {
                return Err(error(
                    "storage_remote_missing",
                    "The remote directory is unavailable.",
                ));
            }
            continue;
        }
        let mut properties = Properties::default();
        let mut found = false;
        for propstat in response.properties {
            if success(&propstat.status) {
                found = true;
                let property = propstat.prop;
                if property.getetag.is_some() {
                    properties.getetag = property.getetag;
                }
                if property.getcontentlength.is_some() {
                    properties.getcontentlength = property.getcontentlength;
                }
                if property.getlastmodified.is_some() {
                    properties.getlastmodified = property.getlastmodified;
                }
                if property.resourcetype.is_some() {
                    properties.resourcetype = property.resourcetype;
                }
            }
        }
        if !found {
            if relative == requested {
                return Err(invalid());
            }
            continue;
        }
        let directory = properties
            .resourcetype
            .is_some_and(|kind| kind.collection.is_some());
        if relative == requested {
            if !directory {
                return Err(error(
                    "storage_remote_file",
                    "Choose a remote directory to browse.",
                ));
            }
            root_seen = true;
            continue;
        }
        let name = parts.last().ok_or_else(invalid)?.clone();
        let revision = digest(&(
            scope,
            &relative,
            &properties.getetag,
            properties.getcontentlength,
            &properties.getlastmodified,
            directory,
        ))?;
        let modified_at = properties
            .getlastmodified
            .and_then(|value| chrono::DateTime::parse_from_rfc2822(&value).ok())
            .map(|value| value.with_timezone(&chrono::Utc).to_rfc3339());
        entries.push(Entry {
            public: StorageEntry {
                path: relative,
                hidden: name.starts_with('.'),
                name,
                kind: if directory {
                    StorageEntryKind::Directory
                } else {
                    StorageEntryKind::File
                },
                size: properties.getcontentlength.unwrap_or_default() as f64,
                modified_at,
                revision,
            },
            etag: properties.getetag,
            length: properties.getcontentlength,
        });
    }
    if !root_seen {
        return Err(invalid());
    }
    entries.sort_by_key(|entry| {
        (
            !matches!(entry.public.kind, StorageEntryKind::Directory),
            entry.public.name.to_lowercase(),
            entry.public.name.clone(),
        )
    });
    Ok(entries)
}

#[cfg(test)]
#[path = "../../../tests/unit/storage_browser/webdav/listing.rs"]
mod tests;
