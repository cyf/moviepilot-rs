use super::merge_search;
use crate::music::{MusicAlbum, MusicArtist, MusicCatalogSource, MusicSearchPage};

fn page(
    artists: Vec<MusicArtist>,
    albums: Vec<MusicAlbum>,
    pages: u32,
    total: u32,
) -> MusicSearchPage {
    MusicSearchPage {
        artists,
        albums,
        page: 1,
        pages,
        total,
    }
}

fn artist(id: &str, name: &str, source: Option<MusicCatalogSource>) -> MusicArtist {
    MusicArtist {
        id: id.to_string(),
        name: name.to_string(),
        sort_name: name.to_string(),
        country: None,
        disambiguation: None,
        image: None,
        source,
    }
}

fn album(
    id: &str,
    title: &str,
    artist_name: &str,
    source: Option<MusicCatalogSource>,
) -> MusicAlbum {
    MusicAlbum {
        id: id.to_string(),
        title: title.to_string(),
        artist_id: None,
        artist_name: artist_name.to_string(),
        release_date: None,
        release_type: None,
        track_count: None,
        cover: None,
        source,
    }
}

#[test]
fn full_first_page_still_interleaves_the_later_source() {
    let first: Vec<_> = (0..25)
        .map(|index| {
            album(
                &format!("mb-{index}"),
                "Other",
                "",
                Some(MusicCatalogSource::MusicBrainz),
            )
        })
        .collect();
    let second = vec![album(
        "exact",
        "Target",
        "Ada",
        Some(MusicCatalogSource::DoubanMusic),
    )];
    let merged = merge_search(
        vec![
            page(Vec::new(), first, 1, 25),
            page(Vec::new(), second, 1, 1),
        ],
        1,
    );
    assert_eq!(merged.albums.len(), 26);
    assert_eq!(merged.albums[1].id, "exact");
    assert_eq!(
        merged.albums[1].source,
        Some(MusicCatalogSource::DoubanMusic)
    );
    assert_eq!(
        merged.albums[0].source,
        Some(MusicCatalogSource::MusicBrainz)
    );
}

#[test]
fn dedupe_keeps_provider_ids_and_collapses_metadata_duplicates() {
    let missing = album("", "Same", "Ada", None);
    let again = album("", "Same", "Ada", Some(MusicCatalogSource::TheAudioDb));
    let left = album("7", "Same", "Ada", Some(MusicCatalogSource::TheAudioDb));
    let right = album("7", "Same", "Ada", Some(MusicCatalogSource::DoubanMusic));
    let merged = merge_search(
        vec![
            page(
                Vec::new(),
                vec![missing, album("", "Same", "Ada", None), left],
                1,
                3,
            ),
            page(Vec::new(), vec![again, right], 1, 2),
        ],
        1,
    );
    let found: Vec<_> = merged
        .albums
        .iter()
        .map(|album| (album.source, album.id.as_str()))
        .collect();
    assert_eq!(
        found,
        vec![
            (None, ""),
            (Some(MusicCatalogSource::TheAudioDb), "7"),
            (Some(MusicCatalogSource::DoubanMusic), "7"),
        ]
    );
}

#[test]
fn same_id_can_be_both_an_artist_and_an_album() {
    let merged = merge_search(
        vec![page(
            vec![artist(
                "7",
                "Coldplay",
                Some(MusicCatalogSource::TheAudioDb),
            )],
            vec![album(
                "7",
                "Parachutes",
                "Coldplay",
                Some(MusicCatalogSource::TheAudioDb),
            )],
            1,
            2,
        )],
        1,
    );
    assert_eq!(merged.artists[0].id, "7");
    assert_eq!(merged.albums[0].id, "7");
}
