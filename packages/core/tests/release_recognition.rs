use moviepilot_core::{models::*, recognize};

fn media(title: &str) -> Media {
    Media {
        episode_group: None,
        episode_order_revision: None,
        provider: Default::default(),
        imdb_id: None,
        facts: Default::default(),
        original_language: None,
        id: 1,
        kind: "tv".into(),
        title: title.into(),
        original_title: String::new(),
        aliases: Vec::new(),
        year: String::new(),
        overview: String::new(),
        poster: None,
        backdrop: None,
        rating: 0.0,
    }
}

#[test]
fn fansub_brackets_keep_either_bilingual_title_and_pixel_height() {
    let parsed = recognize::recognize("[桜都字幕组] 异世界归来的舅舅 / Isekai Ojisan [01][1080p]");
    assert_eq!(parsed.episodes, vec![1]);
    assert!(parsed.season.is_none());
    assert_eq!(parsed.resolution, 1080);
    assert!(recognize::matches_media_title(
        &media("Isekai Ojisan"),
        &parsed.title
    ));
    assert!(recognize::matches_media_title(
        &media("异世界归来的舅舅"),
        &parsed.title
    ));

    let season = recognize::recognize("[云歌字幕组][欢迎来到实力至上主义的教室 第二季][01][1080p]");
    assert_eq!(season.season, Some(2));
    assert_eq!(season.episodes, vec![1]);
    assert!(season.title.contains("欢迎来到实力至上主义的教室"));

    let pack = recognize::recognize("Utawarerumono [TV 01-26 Fin][1920x1080]");
    assert_eq!(pack.episodes, (1..=26).collect::<Vec<_>>());
    assert_eq!(pack.resolution, 1080);
    assert_eq!(pack.title, "Utawarerumono");

    let resolution = recognize::recognize("Movie [720]");
    assert!(resolution.episodes.is_empty());

    let wrapped =
        recognize::recognize("【喵萌奶茶屋】★04月新番★[夏日重現/Summer Time Rendering][15][720p]");
    assert_eq!(wrapped.episodes, vec![15]);
    assert_eq!(wrapped.resolution, 720);
    assert!(recognize::matches_media_title(
        &media("Summer Time Rendering"),
        &wrapped.title
    ));
    assert!(recognize::matches_media_title(
        &media("夏日重現"),
        &wrapped.title
    ));

    let sequel = recognize::recognize(
        "[NC-Raws] 打工吧！魔王大人 第二季 / Hataraku Maou-sama!! - 02 (B-Global 1920x1080 HEVC AAC MKV)",
    );
    assert_eq!(sequel.season, Some(2));
    assert_eq!(sequel.episodes, vec![2]);
    assert_eq!(sequel.resolution, 1080);
    assert!(recognize::matches_media_title(
        &media("打工吧！魔王大人"),
        &sequel.title
    ));
    assert!(recognize::matches_media_title(
        &media("Hataraku Maou-sama!!"),
        &sequel.title
    ));
}

#[test]
fn versioned_and_full_width_episode_markers_keep_the_original_scope() {
    let bracketed = recognize::recognize("【字幕组】【Sword Quest】【07v2】");
    assert_eq!(bracketed.title, "Sword Quest");
    assert_eq!(bracketed.episodes, [7]);

    let revised = recognize::recognize("Sword Quest S02E07v2-E09v3 1080p");
    assert_eq!(revised.title, "Sword Quest");
    assert_eq!(revised.season, Some(2));
    assert_eq!(revised.episodes, [7, 8, 9]);

    let standalone = recognize::recognize("Sword Quest EP07v2 1080p");
    assert_eq!(standalone.title, "Sword Quest");
    assert_eq!(standalone.episodes, [7]);

    for (name, episodes) in [
        ("Sword Quest S002EP07v2-EP09v3 1080p", &[7, 8, 9][..]),
        ("Sword Quest S002 EP07EP09 1080p", &[7, 9][..]),
        ("Sword Quest Season 002 EP07 1080p", &[7][..]),
    ] {
        let parsed = recognize::recognize(name);
        assert_eq!(parsed.title, "Sword Quest", "{name}");
        assert_eq!(parsed.season, Some(2), "{name}");
        assert_eq!(parsed.episodes, episodes, "{name}");
    }
    let conflicting = recognize::recognize("Sword Quest S002EP07 S03 1080p");
    assert_eq!(conflicting.season_conflict, Some(true));
    assert!(conflicting.episodes.is_empty());
}

#[test]
fn season_and_dash_episode_names_work_with_or_without_a_fansub_group() {
    for name in [
        "Made in Abyss S2 - 03v2.mkv",
        "Made in Abyss S2 - 03v2 [1080p].mkv",
        "[SweetSub&LoliHouse] Made in Abyss S2 - 03v2.mkv",
    ] {
        let parsed = recognize::recognize(name);
        assert_eq!(parsed.title, "Made in Abyss", "{name}");
        assert_eq!(parsed.season, Some(2), "{name}");
        assert_eq!(parsed.episodes, [3], "{name}");
    }

    let movie = recognize::recognize("A Film - 2.mkv");
    assert!(movie.season.is_none());
    assert!(movie.episodes.is_empty());
}

#[test]
fn spaced_chinese_episode_markers_preserve_title_and_scope() {
    let absolute = recognize::recognize("一夜新娘 - 第 7 集.mp4");
    assert_eq!(absolute.title, "一夜新娘");
    assert_eq!(absolute.season, None);
    assert_eq!(absolute.episodes, vec![7]);

    let range = recognize::recognize("一夜新娘 第 二 季 第　七 ～ 九 話 1080p");
    assert_eq!(range.title, "一夜新娘");
    assert_eq!(range.season, Some(2));
    assert_eq!(range.episodes, vec![7, 8, 9]);

    let repeated = recognize::recognize("一夜新娘 第 7 集 - 第 9 集.mp4");
    assert_eq!(repeated.title, "一夜新娘");
    assert_eq!(repeated.episodes, vec![7, 8, 9]);

    let movie = recognize::recognize("一夜新娘 2022 1080p");
    assert!(movie.episodes.is_empty());
    assert_eq!(movie.year, Some(2022));
}

#[test]
fn numbered_fansubs_and_short_episode_ranges_preserve_titles() {
    let fansub = recognize::recognize("[AI-Raws] 逆境無頼カイジ #13 (BD HEVC 1920x1080 FLAC)");
    assert_eq!(fansub.title, "逆境無頼カイジ");
    assert_eq!(fansub.episodes, [13]);
    let range = recognize::recognize("The Heart of Genius E13-14 2022 1080p WEB-DL");
    assert_eq!(range.title, "The Heart of Genius");
    assert_eq!(range.episodes, [13, 14]);
    let scoped = recognize::recognize("The Heart of Genius S01 13-14 2022 1080p WEB-DL");
    assert_eq!(scoped.title, "The Heart of Genius");
    assert_eq!(scoped.season, Some(1));
    assert_eq!(scoped.episodes, [13, 14]);
    let pack = recognize::recognize("The Heart of Genius S01 2022-2023 1080p WEB-DL");
    assert_eq!(pack.season, Some(1));
    assert!(pack.episodes.is_empty());
    assert!(recognize::recognize("Film #13 2022 1080p")
        .episodes
        .is_empty());
}

#[test]
fn video_codec_spaces_and_audio_channel_suffixes_follow_release_names() {
    let spaced = recognize::recognize(
        "I Woke Up a Vampire S02 2023 2160p NF WEB-DL DDP5.1 Atmos H 265-HHWEB",
    );
    assert_eq!(spaced.video_codec.as_deref(), Some("H265"));
    assert_eq!(spaced.audio_codec.as_deref(), Some("DDP 5.1 Atmos"));
    let suffix = recognize::recognize("The 355 2022 BluRay 1080p DTS-HD MA5.1 X265.10bit-BeiTai");
    assert_eq!(suffix.title, "The 355");
    assert_eq!(suffix.audio_codec.as_deref(), Some("DTS-HD MA 5.1"));
    assert_eq!(suffix.video_codec.as_deref(), Some("x265 10bit"));
}

#[test]
fn a_part_number_inside_a_movie_title_is_not_a_disc() {
    let movie = recognize::recognize("The Witch Part 2 The Other One 2022 1080p WEB-DL");
    assert!(movie.part.is_none());
    assert!(movie.episodes.is_empty());
    assert_eq!(movie.year, Some(2022));
    assert_eq!(movie.title, "The Witch Part 2 The Other One");

    let disc = recognize::recognize("A.Show.S01E01.CD1.1080p");
    assert_eq!(disc.part.as_deref(), Some("CD1"));
    assert_eq!(disc.episodes, vec![1]);
}

#[test]
fn movie_names_keep_title_years_and_stop_at_alternate_title_markers() {
    for (name, title, year) in [
        (
            "Wonder Woman 1984 2020 BluRay 1080p Atmos TrueHD 7.1 X264-EPiC",
            "Wonder Woman 1984",
            2020,
        ),
        ("Wonder_Woman_1984_2020_1080p", "Wonder Woman 1984", 2020),
        (
            "哆啦A梦：大雄的宇宙小战争 2021 (2022) - 1080p.mp4",
            "哆啦A梦：大雄的宇宙小战争 2021",
            2022,
        ),
        (
            "National.Parks.Adventure.AKA.America.Wild.3D.2016.1080p.Blu-ray.AVC.TrueHD.7.1",
            "National Parks Adventure",
            2016,
        ),
        ("AKA 2023 1080p WEB-DL", "AKA", 2023),
        ("Sense8 S2E1 2015-2017 1080p WEB-DL", "Sense8", 2015),
    ] {
        let parsed = recognize::recognize(name);
        assert_eq!(parsed.title, title, "{name}");
        assert_eq!(parsed.year, Some(year), "{name}");
        assert_eq!(parsed.resolution, 1080, "{name}");
    }
}

#[test]
fn a_leading_fin_range_supplies_episodes_and_the_following_title() {
    let parsed = recognize::recognize("[01-26Fin] JoJo's Bizarre Adventure");
    assert_eq!(parsed.episodes, (1..=26).collect::<Vec<_>>());
    assert_eq!(parsed.title, "JoJo's Bizarre Adventure");

    let words = moviepilot_core::recognize::words::Words::new(&[]).unwrap();
    let preview = words
        .preview(
            "JoJos Bizarre Adventure S01 2012 1080p BluRay",
            "JOJO的奇妙冒险 第一季 / JoJo's Bizarre Adventure [01-26Fin]",
        )
        .unwrap();
    assert_eq!(preview.recognition.season, Some(1));
    assert_eq!(preview.recognition.episodes, (1..=26).collect::<Vec<_>>());
}

#[test]
fn bracketed_show_names_match_either_language() {
    let parsed = recognize::recognize(
        "[GM-Team][国漫][斗破苍穹 第5季][Fights Break Sphere V][2022][05][HEVC][GB][4K]",
    );
    assert_eq!(parsed.season, Some(5));
    assert_eq!(parsed.episodes, vec![5]);
    assert_eq!(parsed.year, Some(2022));
    assert_eq!(parsed.resolution, 2160);
    assert_eq!(parsed.title, "斗破苍穹 / Fights Break Sphere");
    assert!(recognize::matches_media_title(
        &media("斗破苍穹"),
        &parsed.title
    ));
    assert!(recognize::matches_media_title(
        &media("Fights Break Sphere"),
        &parsed.title
    ));

    let sequel = recognize::recognize(
        "[GM-Team][国漫][寻剑 第1季][Sword Quest Season 1][2002][02][AVC][GB][1080P]",
    );
    assert_eq!(sequel.season, Some(1));
    assert_eq!(sequel.episodes, vec![2]);
    assert_eq!(sequel.year, Some(2002));
    assert_eq!(sequel.resolution, 1080);
    assert!(recognize::matches_media_title(
        &media("寻剑"),
        &sequel.title
    ));
    assert!(recognize::matches_media_title(
        &media("Sword Quest"),
        &sequel.title
    ));
}

#[test]
fn bracketed_episode_names_keep_titles_without_metadata_suffixes() {
    for (name, title, episode, resolution, group) in [
        (
            "[Gal to Kyouryuu][02][BDRIP][1080P][H264_FLAC][7CFEE642].mkv",
            "Gal to Kyouryuu",
            2,
            1080,
            None,
        ),
        (
            "[Frieren][02][1080p][7CFEE642].mkv",
            "Frieren",
            2,
            1080,
            None,
        ),
        (
            "[Jade Dynasty][2022][WEB-DL][2160][TV Series][TV 04][LeagueWEB]",
            "Jade Dynasty",
            4,
            0,
            Some("LeagueWEB"),
        ),
        (
            "[ANi][02][Frieren][1080p].mkv",
            "Frieren",
            2,
            1080,
            Some("ANi"),
        ),
    ] {
        let parsed = recognize::recognize(name);
        assert_eq!(parsed.title, title, "{name}");
        assert_eq!(parsed.episodes, [episode], "{name}");
        assert_eq!(parsed.resolution, resolution, "{name}");
        assert_eq!(parsed.release_group.as_deref(), group, "{name}");
        for alias in title.split(" / ") {
            assert!(recognize::matches_media_title(&media(alias), &parsed.title));
        }
    }
}

#[test]
fn a_chinese_season_between_two_titles_keeps_both_names() {
    let parsed = recognize::recognize(
        "[猎户不鸽发布组] 不死者之王 第四季 OVERLORD Ⅳ [02] [1080p] [简中内封] [2022年7月番]",
    );
    assert_eq!(parsed.season, Some(4));
    assert_eq!(parsed.episodes, vec![2]);
    assert_eq!(parsed.resolution, 1080);
    assert_eq!(parsed.year, None);
    assert_eq!(parsed.title, "不死者之王 / OVERLORD");
    assert!(recognize::matches_media_title(
        &media("不死者之王"),
        &parsed.title
    ));
    assert!(recognize::matches_media_title(
        &media("Overlord"),
        &parsed.title
    ));

    let english =
        recognize::recognize("[ANi] OVERLORD 第四季 - 04 [1080P][Baha][WEB-DL][AAC AVC][CHT].mp4");
    assert_eq!(english.season, Some(4));
    assert_eq!(english.episodes, vec![4]);
    assert_eq!(english.resolution, 1080);
    assert_eq!(english.title, "OVERLORD");
    assert_eq!(english.video_codec.as_deref(), Some("AVC"));
    assert_eq!(english.audio_codec.as_deref(), Some("AAC"));
}
