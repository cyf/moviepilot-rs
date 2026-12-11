use super::*;

fn hints(path: &str) -> Hints {
    infer(
        Path::new(r"C:\library"),
        Path::new(path),
        &Words::new(&[]).unwrap(),
    )
    .unwrap()
}

#[test]
fn braced_and_parenthesized_tags_select_tmdb_season_and_episodes() {
    let show = hints(r"C:\library\Show {[tmdbid=42;type=tv;s=1;e=3-4]}\Episode.mkv");
    assert_eq!(show.tmdb, Some(42));
    assert_eq!(show.recognition.season, Some(1));
    assert_eq!(show.recognition.episodes, vec![3, 4]);
    assert_eq!(show.recognition.title, "Episode");

    let movie = hints(r"C:\library\狩猎 (2022) (tmdb-727340).mkv");
    assert_eq!(movie.tmdb, Some(727340));
    assert_eq!(movie.recognition.year, Some(2022));
    assert!(movie.recognition.title.contains('猎'));

    let ignored = hints(r"C:\library\Movie {[tmdbid=0;type=movies]}\Movie.mkv");
    assert_eq!(ignored.tmdb, None);
    assert!(ignored.recognition.season.is_none());
    assert!(ignored.recognition.episodes.is_empty());
}

#[test]
fn conflicting_braced_seasons_are_rejected() {
    match infer(
        Path::new(r"C:\library"),
        Path::new(r"C:\library\Show {[tmdbid=42;s=1]}\Show {[s=2]}.mkv"),
        &Words::new(&[]).unwrap(),
    ) {
        Err(error) => assert_eq!(error.code, "library_match_identity"),
        Ok(_) => panic!("expected conflicting seasons"),
    }
}

#[test]
fn bracketed_episode_names_preserve_delimiters_after_removing_catalog_tags() {
    let words = Words::new(&[]).unwrap();
    let root = Path::new("/library");
    let path = root.join("[Frieren][02][1080p] [tmdb-42].mkv");
    let show = infer(root, &path, &words).unwrap();
    assert_eq!(show.tmdb, Some(42));
    assert_eq!(show.recognition.title, "Frieren");
    assert_eq!(show.recognition.episodes, [2]);
    assert_eq!(show.recognition.resolution, 1080);
}

#[test]
fn selecting_a_tv_title_preserves_season_conflicts() {
    let words = Words::new(&[]).unwrap();
    let root = Path::new("/library");
    let path = root.join("Season 1/Episode.S02E04 [tmdb-42] [tmdb-43].mkv");
    let show = infer_selected_tv(root, &path, &words).unwrap();
    assert_eq!(show.tmdb, None);
    assert_eq!(show.recognition.season_conflict, Some(true));
}

#[test]
fn a_numbered_filename_uses_the_show_folder_for_title_season_and_year() {
    let show = hints(r"C:\library\西部世界 第二季 (2016)\5.mkv");
    assert_eq!(show.recognition.title, "西部世界");
    assert_eq!(show.recognition.season, Some(2));
    assert_eq!(show.recognition.episodes, vec![5]);
    assert_eq!(show.recognition.year, Some(2016));

    let nested = hints(r"C:\library\Breaking Bad (2008)\Season 2\05.mkv");
    assert_eq!(nested.recognition.title, "Breaking Bad");
    assert_eq!(nested.recognition.season, Some(2));
    assert_eq!(nested.recognition.episodes, vec![5]);
    assert_eq!(nested.recognition.year, Some(2008));

    let specials = hints(r"C:\library\Show (2016)\Specials\E02.mkv");
    assert_eq!(specials.recognition.title, "Show");
    assert_eq!(specials.recognition.year, Some(2016));
    assert_eq!(specials.recognition.season, Some(0));
    assert_eq!(specials.recognition.episodes, vec![2]);

    let extras = hints(r"C:\library\Show\SPs\05.mkv");
    assert_eq!(extras.recognition.title, "Show");
    assert_eq!(extras.recognition.season, Some(0));
    assert_eq!(extras.recognition.episodes, vec![5]);
}
