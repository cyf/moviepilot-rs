use super::*;

fn media() -> Media {
    Media {
        episode_group: None,
        episode_order_revision: None,
        provider: Default::default(),
        imdb_id: None,
        facts: Default::default(),
        original_language: None,
        id: 42,
        kind: "tv".into(),
        title: "Example".into(),
        original_title: "Example".into(),
        aliases: Vec::new(),
        year: "2026".into(),
        overview: String::new(),
        poster: None,
        backdrop: None,
        rating: 0.0,
    }
}

#[test]
fn naming_uses_saved_media_identifiers_and_formatted_season() {
    let rules = NamingRules {
        tv: "{{title}}/{{season_fmt}}/{{media_source}}-{{media_id}}-{{imdbid}}-{{vote_average}}{{fileExt}}".into(),
        ..Default::default()
    };
    let mut media = media();
    media.imdb_id = Some("tt0000042".into());
    media.rating = 7.5;
    let renderer = Renderer::new(&rules).unwrap();
    let path = renderer
        .path_in_context(
            &rules,
            &media,
            "Show.S00E02.mkv",
            false,
            RenderContext::default(),
        )
        .unwrap();
    assert_eq!(path, PathBuf::from("Example/S00/tmdb-42-tt0000042-7.5.mkv"));
    assert!(!needs_catalog(&rules, &media));
}

#[test]
fn catalog_supplies_episode_title_air_date_count_and_cast() {
    let rules = NamingRules {
        tv: "{{title}}/{{season_year}}/{{episode_title}} - {{episode_date}} - {{total_episodes}} - {{actors}}{{fileExt}}".into(),
        ..Default::default()
    };
    let catalog = NamingCatalog {
        english_title: None,
        imdb_id: None,
        actors: "Ada、 Bob".into(),
        directors: "Director".into(),
        writers: "Writer".into(),
        collection_name: "Collection".into(),
        collection_id: Some(7),
        seasons: vec![NamingSeason {
            season: 1,
            year: "2026".into(),
            episodes: vec![NamingEpisode {
                episode: 2,
                title: "Pilot: One".into(),
                air_date: "2026-01-02".into(),
            }],
        }],
        ..Default::default()
    };
    let renderer = Renderer::new(&rules).unwrap();
    let path = renderer
        .path_in_context(
            &rules,
            &media(),
            "Show.S01E02.mkv",
            false,
            RenderContext {
                recognition: None,
                classification: None,
                catalog: Some(&catalog),
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(
        path,
        PathBuf::from("Example/2026/Pilot_ One - 2026-01-02 - 1 - Ada、 Bob.mkv")
    );
    let mut media = media();
    assert!(!needs_catalog(&NamingRules::default(), &media));
    assert!(needs_catalog(&rules, &media));
    media.kind = "movie".into();
    assert!(!needs_catalog(&rules, &media));
}
