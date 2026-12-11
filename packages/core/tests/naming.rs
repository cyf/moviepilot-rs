use moviepilot_core::{models::*, naming, organize, vault::Vault, Engine, Result};
use serde_json::json;
use std::{fs, path::Path, sync::Arc};
use tempfile::tempdir;
use wiremock::{
    matchers::{method, path},
    Mock, MockServer, ResponseTemplate,
};

struct EmptyVault;
impl Vault for EmptyVault {
    fn get(&self, _: &str) -> Result<String> {
        Ok("test-secret".into())
    }
    fn set(&self, _: &str, _: &str) -> Result<()> {
        Ok(())
    }
}
fn media(kind: &str) -> Media {
    serde_json::from_value(json!({"id":42,"kind":kind,"title":"A Film","original_title":"原名","year":"2026","overview":"","poster":null,"backdrop":null,"rating":0})).unwrap()
}
fn render(rules: &NamingRules, kind: &str, filename: &str) -> Result<String> {
    naming::preview(&NamingPreviewRequest {
        rules: rules.clone(),
        media: media(kind),
        filename: filename.into(),
        multiple_files: false,
    })
}

#[test]
fn a_missing_catalog_year_uses_the_recognized_release_year() {
    let rules = NamingRules {
        movie: "{{year}}/{{title_year}}{{fileExt}}".into(),
        ..Default::default()
    };
    let mut media = media("movie");
    media.year.clear();
    let path = naming::preview(&NamingPreviewRequest {
        rules,
        media,
        filename: "A.Film.2026.mkv".into(),
        multiple_files: false,
    })
    .unwrap();
    assert_eq!(path, "2026/A Film (2026).mkv");
}

#[test]
fn default_layout_and_custom_jinja_quality_episode_paths() {
    let mut rules = NamingRules::default();
    naming::validate(&rules).unwrap();
    assert_eq!(
        render(&rules, "movie", "Release.mkv").unwrap(),
        "Movies/A Film (2026) [tmdb-42]/A Film (2026).mkv"
    );
    assert_eq!(
        render(&rules, "tv", "Show.S00E02E04.mkv").unwrap(),
        "TV/A Film (2026) [tmdb-42]/Season 00/A Film (2026) - S00E02E04.mkv"
    );
    assert_eq!(
        render(&rules, "movie", "A.Film.2026.CD1.mkv").unwrap(),
        "Movies/A Film (2026) [tmdb-42]/A Film (2026)-CD1.mkv"
    );
    assert_eq!(
        render(&rules, "tv", "Show.S01E02.DISC2.mkv").unwrap(),
        "TV/A Film (2026) [tmdb-42]/Season 01/A Film (2026) - S01E02-DISC2.mkv"
    );
    rules.movie = "{{title}}{% if effect %}-{{effect}}{% endif %}{{fileExt}}".into();
    assert_eq!(
        render(&rules, "movie", "A.Film.2026.2160p.HDR10+.DV.mkv").unwrap(),
        "A Film-HDR10+ DV.mkv"
    );
    rules.movie = "{{title}}{% if releaseGroup %}-{{releaseGroup}}{% endif %}{% if videoCodec %}.{{videoCodec}}{% endif %}{% if audioCodec %}.{{audioCodec}}{% endif %}{{fileExt}}".into();
    assert_eq!(
        render(&rules, "movie", "A.Film.2026.1080p.WEB-DL.H264.DTS-NTb.mkv").unwrap(),
        "A Film-NTb.H264.DTS.mkv"
    );
    rules.movie = "{{title}}{% if webSource %}-{{webSource}}{% endif %}{% if fps %}-{{fps}}fps{% endif %}{{fileExt}}".into();
    assert_eq!(
        render(&rules, "movie", "A.Film.2026.2160p.NF.WEB-DL.60FPS.mkv").unwrap(),
        "A Film-Netflix-60fps.mkv"
    );
    rules.movie = "{{title_year}}.{{resource_term}}.{{videoBit}}{{fileExt}}".into();
    assert_eq!(
        render(
            &rules,
            "movie",
            "A.Film.2026.2160p.WEB-DL.HDR.H.265.10bit.mkv",
        )
        .unwrap(),
        "A Film (2026).WEB-DL HDR 2160p.10bit.mkv"
    );
    rules = NamingRules::default();
    assert_eq!(
        render(&rules, "tv", "Unknown.mp4").unwrap(),
        "TV/A Film (2026) [tmdb-42]/Unknown.mp4"
    );
    rules.tv="Series/{{original_title}}/{{season_number}}/{{title|replace(' ', '.')}}.{{season_episode}}{% if videoFormat %}.{{videoFormat}}{% endif %}.{{resourceType}}{{fileExt}}".into();
    assert_eq!(
        render(&rules, "tv", "Show.S01E02-E04.2160p.WEB-DL.mkv").unwrap(),
        "Series/原名/1/A.Film.S01E02E03E04.2160p.WEB-DL.mkv"
    );
    rules.tv = "{{title}}/{% for ep in episode_numbers %}E{{ep}}{% endfor %}{{fileExt}}".into();
    assert_eq!(
        render(&rules, "tv", "Show.S01E02E04.mkv").unwrap(),
        "A Film/E2E4.mkv"
    );
}

#[test]
fn english_release_name_uses_the_english_title_in_a_bilingual_filename() {
    let rules = NamingRules {
        tv: "{% if en_name %}{{en_name}}{% else %}{{title}}{% endif %} - {{season_episode}}{{fileExt}}".into(),
        ..Default::default()
    };
    for (filename, expected) in [
        (
            "[GM-Team][寻剑 第1季][Sword Quest Season 1][02][1080p].mkv",
            "Sword Quest - S01E02.mkv",
        ),
        ("Sword.Quest.S01E02.mkv", "Sword Quest - S01E02.mkv"),
        ("寻剑.S01E02.mkv", "A Film - S01E02.mkv"),
    ] {
        assert_eq!(render(&rules, "tv", filename).unwrap(), expected);
    }
}

#[test]
fn movie_cut_templates_keep_two_versions_in_separate_files() {
    let rules = NamingRules {
        movie: "{{title}}{% if movie_cut %} - {{movie_cut}}{% endif %}{{fileExt}}".into(),
        ..Default::default()
    };
    naming::validate(&rules).unwrap();
    for (filename, expected) in [
        (
            "A.Film.2026.Theatrical.Cut.1080p.mkv",
            "A Film - Theatrical.mkv",
        ),
        (
            "A.Film.2026.Director’s.Cut.1080p.mkv",
            "A Film - Director's Cut.mkv",
        ),
        (
            "A Film Extended Cut 2026 1080p.mkv",
            "A Film - Extended.mkv",
        ),
        ("A.Film.2026.1080p.mkv", "A Film.mkv"),
    ] {
        assert_eq!(render(&rules, "movie", filename).unwrap(), expected);
        assert_eq!(
            moviepilot_core::recognize::recognize(filename).title,
            "A Film"
        );
    }
}

#[test]
fn templates_reject_traversal_absolute_reserved_and_ambiguous_output() {
    for template in [
        "../{{title}}{{fileExt}}",
        "/{{title}}{{fileExt}}",
        "C:/{{title}}{{fileExt}}",
        "\\\\server\\share\\{{title}}{{fileExt}}",
        "folder//{{title}}{{fileExt}}",
        "folder/./{{title}}{{fileExt}}",
        "CON/file{{fileExt}}",
        "LPT1.txt/file{{fileExt}}",
        "folder./file{{fileExt}}",
        " folder/file{{fileExt}}",
        "file.mp4",
        "{{fileExt}}",
        "file\n{{fileExt}}",
    ] {
        let rules = NamingRules {
            movie: template.into(),
            ..Default::default()
        };
        assert_eq!(
            render(&rules, "movie", "a.mkv").unwrap_err().code,
            "naming_path",
            "{template}"
        );
    }
    for template in [
        "{{typo}}.mkv",
        "{% if year %}file{{fileExt}}{% else %}{{typo}}{{fileExt}}{% endif %}",
        "{% invalid %}",
    ] {
        let rules = NamingRules {
            movie: template.into(),
            ..Default::default()
        };
        assert_eq!(
            render(&rules, "movie", "a.mkv").unwrap_err().code,
            "naming_template"
        );
    }
    let rules = NamingRules {
        movie: "{% if year == '1990' %}../{% endif %}{{title}}{{fileExt}}".into(),
        ..Default::default()
    };
    naming::validate(&rules).unwrap();
    let mut request = NamingPreviewRequest {
        rules,
        media: media("movie"),
        filename: "a.mkv".into(),
        multiple_files: false,
    };
    request.media.year = "1990".into();
    assert_eq!(naming::preview(&request).unwrap_err().code, "naming_path");
}

#[test]
fn portable_fields_do_not_create_directories_and_rendering_is_bounded() {
    assert_eq!(naming::safe_name(" CON.txt "), "_CON.txt");
    assert_eq!(naming::safe_name("COM¹.txt"), "_COM¹.txt");
    assert_eq!(naming::safe_name("NUL .txt"), "_NUL .txt");
    assert_eq!(naming::safe_name("../../bad:name."), ".._.._bad_name");
    assert!(naming::safe_name(&"中".repeat(150)).len() <= 150);
    for template in [
        "{% for x in range(1000000) %}{% set y = x %}{% endfor %}file{{fileExt}}",
        "{% for x in range(1000) %}abcdefghij{% endfor %}{{fileExt}}",
    ] {
        let rules = NamingRules {
            movie: template.into(),
            ..Default::default()
        };
        assert_eq!(
            render(&rules, "movie", "a.mkv").unwrap_err().code,
            "naming_template"
        );
    }
    let mut rules = NamingRules {
        movie: format!("{}{{{{fileExt}}}}", "a".repeat(241)),
        ..Default::default()
    };
    assert_eq!(
        render(&rules, "movie", "a.mkv").unwrap_err().code,
        "naming_path"
    );
    rules.movie = "x".repeat(4097);
    assert_eq!(
        render(&rules, "movie", "a.mkv").unwrap_err().code,
        "naming_template"
    );
    let mut request = NamingPreviewRequest {
        rules: NamingRules::default(),
        media: media("movie"),
        filename: "a.mkv".into(),
        multiple_files: false,
    };
    request.media.title = "../../../NUL: title".into();
    assert!(!naming::preview(&request).unwrap().contains("../"));
    request.filename = "/outside/a.mkv".into();
    assert_eq!(
        naming::preview(&request).unwrap_err().code,
        "naming_template"
    );
}

#[test]
fn destination_preparation_rejects_linked_directories_before_creating_children() {
    let root = tempdir().unwrap();
    let library = root.path().join("library");
    let outside = root.path().join("outside");
    fs::create_dir(&library).unwrap();
    fs::create_dir(&outside).unwrap();
    let link = library.join("redirect");
    #[cfg(unix)]
    std::os::unix::fs::symlink(&outside, &link).unwrap();
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let output = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(&link)
            .arg(&outside)
            .creation_flags(0x08000000)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
    let destination = link.join("must-not-be-created").join("movie.mkv");
    assert_eq!(
        organize::prepare_parent(&library, &destination)
            .unwrap_err()
            .code,
        "unsafe_path"
    );
    assert!(!outside.join("must-not-be-created").exists());
    assert_eq!(
        organize::prepare_parent(&library, &outside.join("movie.mkv"))
            .unwrap_err()
            .code,
        "unsafe_path"
    );
    let safe = library.join("new").join("movie.mkv");
    organize::prepare_parent(&library, &safe).unwrap();
    assert!(library.join("new").is_dir());
    assert!(!safe.exists());
}

#[test]
fn custom_multi_file_names_and_case_collisions_are_previewed_without_writes() {
    let root = tempdir().unwrap();
    let source = root.path().join("input");
    fs::create_dir(&source).unwrap();
    fs::write(source.join("First.mkv"), b"one").unwrap();
    fs::write(source.join("Second.mkv"), b"two").unwrap();
    let library = root.path().join("library");
    let default = organize::preview(&source, &library, &media("movie")).unwrap();
    assert!(default.entries.iter().all(|entry| !entry.collision));
    assert!(default.entries[0]
        .destination
        .ends_with("A Film (2026) - First.mkv"));
    let mut rules = NamingRules {
        movie: "{{title}}/single{{fileExt}}".into(),
        ..Default::default()
    };
    let duplicate =
        organize::preview_with_rules(&source, &library, &media("movie"), &rules).unwrap();
    assert!(duplicate.entries[1].collision);
    rules.movie = "{{title}}/{{original_name}}{{fileExt}}".into();
    fs::remove_file(source.join("Second.mkv")).unwrap();
    fs::write(source.join("FIRST.mkv"), b"two").unwrap();
    // Case-sensitive hosts can create both paths; Windows may resolve them to the same source.
    let plan = organize::preview_with_rules(&source, &library, &media("movie"), &rules).unwrap();
    if plan.entries.len() == 2 {
        assert!(plan.entries.iter().any(|entry| entry.collision));
    }
    assert!(!library.exists());
}

#[test]
fn movie_naming_uses_the_folder_title_when_the_filename_only_describes_subtitles() {
    let root = tempdir().unwrap();
    let source = root.path().join("A.Film.2026");
    fs::create_dir(&source).unwrap();
    fs::write(source.join("简体中字.mkv"), b"film").unwrap();
    let library = root.path().join("library");
    let rules = NamingRules {
        movie: "{{name}}{{fileExt}}".into(),
        ..Default::default()
    };
    let plan = organize::preview_with_rules(&source, &library, &media("movie"), &rules).unwrap();
    assert_eq!(
        std::path::Path::new(&plan.entries[0].destination)
            .file_name()
            .unwrap(),
        "A Film.mkv"
    );
}

#[test]
fn numbered_discs_get_a_disc_folder_and_part_tokens_stay_in_the_filename() {
    let root = tempdir().unwrap();
    let library = root.path().join("library");
    let movie = root.path().join("movie");
    fs::create_dir(&movie).unwrap();
    fs::write(movie.join("A.Film.2026.CD1.mkv"), b"disc").unwrap();
    fs::write(movie.join("A.Film.2026.PARTII.mkv"), b"part").unwrap();
    let plan = organize::preview(&movie, &library, &media("movie")).unwrap();
    let destination = |name: &str| {
        plan.entries
            .iter()
            .find(|entry| entry.source.ends_with(name))
            .unwrap()
            .destination
            .replace('\\', "/")
    };
    let cd = destination("CD1.mkv");
    assert!(cd.contains("/Disc 1/"), "{cd}");
    assert!(cd.ends_with("-CD1.mkv"), "{cd}");
    let part = destination("PARTII.mkv");
    assert!(part.ends_with("-PARTII.mkv"), "{part}");
    assert!(!part.contains("/Disc "), "{part}");
    let season = root.path().join("Show.S01D2");
    fs::create_dir(&season).unwrap();
    fs::write(season.join("Show.S01E01.m2ts"), b"bdmv").unwrap();
    let mut show = media("tv");
    show.title = "A Show".into();
    let plan = organize::preview(&season, &library, &show).unwrap();
    assert!(plan.entries[0]
        .destination
        .replace('\\', "/")
        .contains("Season 01/Disc 2/"));
}

#[test]
fn legacy_settings_default_rules_and_rejected_settings_preserve_previous_config() {
    let root = tempdir().unwrap();
    let engine = Engine::with_vault(root.path(), Arc::new(EmptyVault)).unwrap();
    let mut legacy = serde_json::to_value(Settings::initial()).unwrap();
    legacy.as_object_mut().unwrap().remove("naming");
    engine.db.put("settings", "main", &legacy).unwrap();
    assert_eq!(
        engine.settings().unwrap().naming.movie,
        NamingRules::default().movie
    );
    let mut settings = engine.settings().unwrap();
    settings.naming.movie = "{{title}}/{{original_name}}{{fileExt}}".into();
    engine.save_settings(settings.clone()).unwrap();
    settings.naming.movie = "../bad{{fileExt}}".into();
    assert_eq!(
        engine.save_settings(settings).unwrap_err().code,
        "naming_path"
    );
    assert_eq!(
        engine.settings().unwrap().naming.movie,
        "{{title}}/{{original_name}}{{fileExt}}"
    );
    drop(engine);
    let engine = Engine::with_vault(root.path(), Arc::new(EmptyVault)).unwrap();
    assert_eq!(
        engine.settings().unwrap().naming.movie,
        "{{title}}/{{original_name}}{{fileExt}}"
    );
}

#[tokio::test]
async fn confirmed_preview_survives_rule_changes_and_restart() {
    let root = tempdir().unwrap();
    let server = MockServer::start().await;
    let source = root.path().join("Original.1080p.mkv");
    fs::write(&source, b"preserved-video").unwrap();
    Mock::given(method("POST"))
        .and(path("/api/v2/auth/login"))
        .respond_with(ResponseTemplate::new(200).set_body_string("Ok."))
        .mount(&server)
        .await;
    Mock::given(method("GET")).and(path("/api/v2/torrents/info")).respond_with(ResponseTemplate::new(200).set_body_json(json!([{"hash":"1111111111111111111111111111111111111111","name":"Original","progress":1.0,"state":"uploading","content_path":source.to_string_lossy(),"category":"moviepilot"}]))).mount(&server).await;
    let engine = Engine::with_vault(root.path(), Arc::new(EmptyVault)).unwrap();
    let mut settings = engine.settings().unwrap();
    settings.qbittorrent_url = server.uri();
    settings.library_path = root.path().join("library").to_string_lossy().into();
    settings.naming.movie = "Custom/{{title}}/{{original_name}}{{fileExt}}".into();
    engine.save_settings(settings).unwrap();
    let plan = engine
        .preview_organization("1111111111111111111111111111111111111111", media("movie"))
        .await
        .unwrap();
    assert!(Path::new(&plan.entries[0].destination).ends_with("Custom/A Film/Original.1080p.mkv"));
    assert!(!Path::new(&plan.entries[0].destination).exists());
    let mut settings = engine.settings().unwrap();
    settings.naming = NamingRules::default();
    engine.save_settings(settings).unwrap();
    drop(engine);
    let engine = Engine::with_vault(root.path(), Arc::new(EmptyVault)).unwrap();
    engine.execute_organization(&plan.id).await.unwrap();
    assert_eq!(fs::read(&source).unwrap(), b"preserved-video");
    assert_eq!(
        fs::read(&plan.entries[0].destination).unwrap(),
        b"preserved-video"
    );
    assert_eq!(engine.dashboard().unwrap().library_items, 1);
    assert_eq!(
        engine
            .execute_organization(&plan.id)
            .await
            .unwrap_err()
            .code,
        "not_found"
    );
}
