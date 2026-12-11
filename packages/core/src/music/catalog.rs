//! Ordered music-source merge: dedupe inside a source, then interleave.
//!
//! Identity is provider plus entity plus native id. Rows without an id fall
//! back to compact title and artist text, including across sources.

use super::{MusicAlbum, MusicArtist, MusicCatalogSource, MusicSearchPage};
use std::collections::HashSet;

pub(crate) fn stamp(mut page: MusicSearchPage, source: MusicCatalogSource) -> MusicSearchPage {
    for artist in &mut page.artists {
        artist.source = Some(source);
    }
    for album in &mut page.albums {
        album.source = Some(source);
    }
    page
}

pub(crate) fn merge_search(groups: Vec<MusicSearchPage>, page: u32) -> MusicSearchPage {
    let artist_groups: Vec<Vec<MusicArtist>> = groups
        .iter()
        .map(|group| dedupe_artists(group.artists.clone(), false))
        .collect();
    let album_groups: Vec<Vec<MusicAlbum>> = groups
        .iter()
        .map(|group| dedupe_albums(group.albums.clone(), false))
        .collect();
    let artists = dedupe_artists(interleave(&artist_groups), true);
    let albums = dedupe_albums(interleave(&album_groups), true);
    let pages = groups
        .iter()
        .map(|group| group.pages)
        .max()
        .unwrap_or(1)
        .clamp(1, 500);
    let total = groups
        .iter()
        .fold(0u32, |total, group| total.saturating_add(group.total));
    MusicSearchPage {
        artists,
        albums,
        page,
        pages,
        total,
    }
}

fn interleave<T: Clone>(groups: &[Vec<T>]) -> Vec<T> {
    let width = groups.iter().map(Vec::len).max().unwrap_or(0);
    let mut merged = Vec::new();
    for index in 0..width {
        for group in groups {
            if let Some(item) = group.get(index) {
                merged.push(item.clone());
            }
        }
    }
    merged
}

fn dedupe_artists(artists: Vec<MusicArtist>, across_sources: bool) -> Vec<MusicArtist> {
    let mut seen = HashSet::new();
    artists
        .into_iter()
        .filter(|artist| seen.insert(artist_identity(artist, across_sources)))
        .collect()
}

fn dedupe_albums(albums: Vec<MusicAlbum>, across_sources: bool) -> Vec<MusicAlbum> {
    let mut seen = HashSet::new();
    albums
        .into_iter()
        .filter(|album| seen.insert(album_identity(album, across_sources)))
        .collect()
}

fn artist_identity(artist: &MusicArtist, across_sources: bool) -> String {
    let id = artist.id.trim();
    if id.is_empty() {
        return format!(
            "meta:artist:{}:{}",
            compact(&artist.name),
            compact(artist.disambiguation.as_deref().unwrap_or(""))
        );
    }
    scoped_id(artist.source, "artist", id, across_sources)
}

fn album_identity(album: &MusicAlbum, across_sources: bool) -> String {
    let id = album.id.trim();
    if id.is_empty() {
        return format!(
            "meta:album:{}:{}",
            compact(&album.title),
            compact(&album.artist_name)
        );
    }
    scoped_id(album.source, "album", id, across_sources)
}

fn scoped_id(
    source: Option<MusicCatalogSource>,
    entity: &str,
    id: &str,
    across_sources: bool,
) -> String {
    let id = id.to_lowercase();
    if across_sources {
        format!("{}:{entity}:{id}", source_token(source))
    } else {
        format!("{entity}:{id}")
    }
}

fn source_token(source: Option<MusicCatalogSource>) -> &'static str {
    match source {
        Some(MusicCatalogSource::MusicBrainz) => "musicbrainz",
        Some(MusicCatalogSource::TheAudioDb) => "theaudiodb",
        Some(MusicCatalogSource::DoubanMusic) => "doubanmusic",
        None => "unknown",
    }
}

fn compact(value: &str) -> String {
    value
        .chars()
        .filter(|character| !character.is_whitespace())
        .flat_map(|character| character.to_lowercase())
        .collect()
}

#[cfg(test)]
#[path = "../../tests/unit/music/catalog.rs"]
mod tests;
