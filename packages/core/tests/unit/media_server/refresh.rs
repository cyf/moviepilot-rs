use super::*;

fn library(id: &str, path: &str) -> ServerLibrary {
    ServerLibrary {
        id: id.into(),
        name: id.into(),
        kind: "tv".into(),
        locations: vec![path.into()],
    }
}

#[test]
fn uses_the_deepest_library_and_combines_scans_for_a_directory() {
    let libraries = [
        library("all", "/media"),
        library("tv", "/media/TV"),
        library("other", "/media/TV Extra"),
    ];
    let files = [
        "/media/TV/Show/S01/e01.mkv".into(),
        "/media/TV/Show/S01/e02.mkv".into(),
        "/media/TV/Show/S02/e01.mkv".into(),
        "/media/TV Extra/e01.mkv".into(),
    ];
    assert_eq!(
        scans(&libraries, &files, true),
        Some(BTreeSet::from([
            ("tv", Some("/media/TV/Show/S01".into())),
            ("tv", Some("/media/TV/Show/S02".into())),
            ("other", Some("/media/TV Extra".into())),
        ]))
    );
    assert_eq!(
        scans(&libraries, &files, false),
        Some(BTreeSet::from([("tv", None), ("other", None)]))
    );
}

#[test]
fn matches_windows_and_unc_paths_independently_of_the_host() {
    let libraries = [library("tv", "d:/tv"), library("nas", r"\\nas\Share")];
    let files = [
        r"\\?\D:\TV\Show\episode.mkv".into(),
        r"\\?\UNC\NAS\share\Show\episode.mkv".into(),
    ];
    assert_eq!(
        scans(&libraries, &files, true),
        Some(BTreeSet::from([
            ("tv", Some("D:/TV/Show".into())),
            ("nas", Some("//NAS/share/Show".into())),
        ]))
    );
}

#[test]
fn requires_every_destination_to_have_an_unambiguous_root() {
    let libraries = [
        library("tv", "/media/TV"),
        library("also-tv", "/media/TV"),
        library("films", "/media/Films"),
    ];
    for path in [
        "/media/TV/Show/e01.mkv",
        "/media/Films Extra/film.mkv",
        "/media/films/film.mkv",
        "/media/Films/../other.mkv",
        "/remote/other.mkv",
    ] {
        let files = ["/media/Films/film.mkv".into(), path.into()];
        assert_eq!(scans(&libraries, &files, false), None, "{path}");
    }
}

#[test]
fn translates_the_longest_mapped_prefix_and_rejects_duplicate_roots() {
    let mappings = [
        PathMapping {
            local: "d:/Media".into(),
            remote: "/library".into(),
        },
        PathMapping {
            local: r"D:\Media\TV".into(),
            remote: "/shows".into(),
        },
    ];
    validate_scan_paths(&mappings).unwrap();
    let paths = translated_paths(
        &[
            r"D:\MEDIA\TV\Show\e01.mkv".into(),
            r"d:\media\TV extra\video.mkv".into(),
            "/somewhere/film.mkv".into(),
        ],
        &mappings,
    );
    assert_eq!(
        paths,
        [
            "/shows/Show/e01.mkv",
            "/library/TV extra/video.mkv",
            "/somewhere/film.mkv"
        ]
    );
    let duplicate = PathMapping {
        local: "D:/MEDIA/".into(),
        remote: "/other".into(),
    };
    assert_eq!(
        validate_scan_paths(&[mappings[0].clone(), duplicate])
            .unwrap_err()
            .code,
        "server_validation"
    );
}
