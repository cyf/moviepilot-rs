use moviepilot_core::{
    automation,
    downloads::selection::{
        assign_file_ids, plan_downloader_files, plan_episode_files, EpisodeFilePlan,
    },
    models::*,
    recognize::{self, words::Words},
    torrent,
};

fn words() -> Words {
    Words::new(&[]).unwrap()
}
fn subscription() -> Subscription {
    serde_json::from_value(serde_json::json!({
        "id":"tv:42:1","media":{"id":42,"kind":"tv","title":"A Show","original_title":"A Show","year":"2026","overview":"","poster":null,"backdrop":null,"rating":8.0},
        "query":"A Show","min_seeders":0,"required":"","excluded":"","interval_minutes":60,"enabled":true,"last_run":null,"season":1,"end_episode":3
    })).unwrap()
}
fn torrent(files: &[(&str, u64)]) -> Vec<u8> {
    torrent_in("A.Show.S01", files)
}
fn torrent_in(root: &str, files: &[(&str, u64)]) -> Vec<u8> {
    let entries: String = files
        .iter()
        .map(|(name, length)| format!("d6:lengthi{length}e4:pathl{}:{name}ee", name.len()))
        .collect();
    let pieces = "12345678901234567890".repeat(
        files
            .iter()
            .map(|(_, length)| length)
            .sum::<u64>()
            .div_ceil(16) as usize,
    );
    format!(
        "d4:infod5:filesl{entries}e4:name{}:{root}12:piece lengthi16e6:pieces{}:{pieces}ee",
        root.len(),
        pieces.len()
    )
    .into_bytes()
}

#[test]
fn exact_episode_files_do_not_need_a_selection_plan() {
    let bytes = torrent(&[("A.Show.S01E02.mkv", 1), ("A.Show.S01E03.mkv", 1)]);
    assert_eq!(
        plan_episode_files(&bytes, 1, &[2, 3], &words()).unwrap(),
        None
    );
}

#[test]
fn season_pack_plan_keeps_selected_episodes_and_matching_sidecars() {
    let bytes = torrent(&[
        ("A.Show.S01E01.mkv", 1),
        ("A.Show.S01E02.mkv", 1),
        ("A.Show.S01E03.mkv", 1),
        ("A.Show.S01E02.srt", 1),
        ("sample.S01E02.mkv", 1),
    ]);
    let plan = plan_episode_files(&bytes, 1, &[2, 3], &words())
        .unwrap()
        .unwrap();
    let paths = torrent::files(&bytes).unwrap();
    assert_eq!(
        plan.unwanted,
        vec![paths[0].path.clone(), paths[4].path.clone()]
    );
    assert_eq!(
        plan.wanted,
        vec![
            paths[1].path.clone(),
            paths[2].path.clone(),
            paths[3].path.clone()
        ]
    );
}

#[test]
fn season_pack_selection_keeps_versioned_episode_files_and_subtitles() {
    let bytes = torrent(&[
        ("【字幕组】【A Show】【01v2】.mkv", 1),
        ("E02v2.mkv", 1),
        ("E02v2.srt", 1),
    ]);
    let plan = plan_episode_files(&bytes, 1, &[2], &words())
        .unwrap()
        .unwrap();
    let paths = torrent::files(&bytes).unwrap();
    assert_eq!(plan.unwanted, [paths[0].path.clone()]);
    assert_eq!(plan.wanted, [paths[1].path.clone(), paths[2].path.clone()]);
}

#[test]
fn season_pack_selection_uses_the_season_in_a_named_folder() {
    let bytes = torrent_in(
        "A.Show.S02",
        &[
            ("A.Show.EP01.mkv", 1),
            ("A.Show.EP02.mkv", 1),
            ("A.Show.EP02.en.srt", 1),
        ],
    );
    let plan = plan_episode_files(&bytes, 2, &[2], &words())
        .unwrap()
        .unwrap();
    assert_eq!(
        plan.wanted,
        [
            "A.Show.S02/A.Show.EP02.mkv",
            "A.Show.S02/A.Show.EP02.en.srt"
        ]
    );
    assert_eq!(plan.unwanted, ["A.Show.S02/A.Show.EP01.mkv"]);

    let listed = [
        (0, "A.Show.S02/A.Show.EP01.mkv"),
        (2, "A.Show.S02/A.Show.EP02.mkv"),
        (5, "A.Show.S02/A.Show.EP02.en.srt"),
    ];
    assert_eq!(
        plan_downloader_files(&listed, 2, &[2], &words()).unwrap(),
        Some((vec![2, 5], vec![0]))
    );
    assert!(plan_downloader_files(&listed, 3, &[2], &words()).is_err());
    assert!(plan_downloader_files(&[(0, "A.Show.EP02.mkv")], 2, &[2], &words()).is_err());
}

#[test]
fn a_file_that_mixes_selected_and_unwanted_episodes_is_not_submitted() {
    let bytes = torrent(&[("A.Show.S01E01-E02.mkv", 2)]);
    assert_eq!(
        plan_episode_files(&bytes, 1, &[2], &words())
            .unwrap_err()
            .code,
        "subscription_pack_incomplete"
    );
}

#[test]
fn another_season_inside_the_pack_is_rejected_before_submission() {
    let bytes = torrent(&[("A.Show.S01E02.mkv", 1), ("A.Show.S02E01.mkv", 1)]);
    assert_eq!(
        plan_episode_files(&bytes, 1, &[2], &words())
            .unwrap_err()
            .code,
        "subscription_pack_incomplete"
    );
}

#[test]
fn file_ids_match_by_suffix_and_reject_ambiguous_names() {
    let plan = EpisodeFilePlan {
        wanted: vec!["A.Show.S01/A.Show.S01E02.mkv".into()],
        unwanted: vec!["A.Show.S01/A.Show.S01E01.mkv".into()],
    };
    let (wanted, unwanted) = assign_file_ids(
        &[
            (4, "A.Show.S01E01.mkv"),
            (7, "A.Show.S01/A.Show.S01E02.mkv"),
        ],
        &plan,
    )
    .unwrap();
    assert_eq!((wanted, unwanted), (vec![7], vec![4]));
    let ambiguous = EpisodeFilePlan {
        wanted: vec!["A/E02.mkv".into()],
        unwanted: vec!["B/E01.mkv".into(), "C/E01.mkv".into()],
    };
    assert_eq!(
        assign_file_ids(&[(1, "E02.mkv"), (2, "E01.mkv")], &ambiguous)
            .unwrap_err()
            .code,
        "download_file_selection"
    );
}

#[test]
fn downloader_file_names_select_episode_indexes() {
    let listed = [
        (0, "A.Show.S01E01.mkv"),
        (2, "A.Show.S01E02.mkv"),
        (5, "A.Show.S01E02.srt"),
    ];
    assert_eq!(
        plan_downloader_files(&listed, 1, &[2], &words()).unwrap(),
        Some((vec![2, 5], vec![0]))
    );
}

#[test]
fn scope_accepts_a_later_episode_range_and_wider_titles_only_when_they_name_every_episode() {
    let mut sub = subscription();
    sub.start_episode = 2;
    let pack = recognize::recognize("A.Show.S01.2160p.WEB-DL");
    assert_eq!(
        automation::scope(&sub, &pack),
        Some(AcquisitionScope::Episodes {
            season: 1,
            episodes: vec![2, 3]
        })
    );
    sub.end_episode = None;
    assert!(automation::scope(&sub, &pack).is_none());
    sub.episode_policy = EpisodePolicy::Metadata;
    assert_eq!(
        automation::scope(&sub, &pack),
        Some(AcquisitionScope::Season { season: 1 })
    );
    sub.episode_policy = EpisodePolicy::Manual;
    sub.end_episode = Some(3);
    let wider = recognize::recognize("A.Show.S01E01-E10.2160p.WEB-DL");
    assert_eq!(
        automation::scope(&sub, &wider),
        Some(AcquisitionScope::Episodes {
            season: 1,
            episodes: vec![2, 3]
        })
    );
    let short = recognize::recognize("A.Show.S01E01.2160p.WEB-DL");
    assert!(automation::scope(&sub, &short).is_none());
}
