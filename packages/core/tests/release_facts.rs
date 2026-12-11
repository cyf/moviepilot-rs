use moviepilot_core::{
    models::*,
    providers::{self, IndexerProvider, MetadataProvider, Prowlarr, SiteProvider, Tmdb},
    rss,
    sites::DirectSite,
};
use serde_json::json;
use wiremock::{matchers::path, Mock, MockServer, ResponseTemplate};

#[tokio::test]
async fn prowlarr_retains_source_music_categories_without_guessing_from_names_or_titles() {
    let server = MockServer::start().await;
    let cases = [
        (
            json!([{"id":3000,"name":"音频"},{"id":3040,"name":"Lossless"}]),
            Some(ReleaseMediaCategory::Music),
        ),
        (
            json!([{"id":2000,"name":"Audio"}]),
            Some(ReleaseMediaCategory::Video),
        ),
        (
            json!([{"id":5000,"name":"TV"}]),
            Some(ReleaseMediaCategory::Video),
        ),
        (
            json!([{"id":7000,"name":"Books"}]),
            Some(ReleaseMediaCategory::Other),
        ),
        (
            json!([{"id":6000,"name":"Adult"}]),
            Some(ReleaseMediaCategory::Other),
        ),
        (
            json!([{"id":3000},{"id":5000},{"id":3010}]),
            Some(ReleaseMediaCategory::Mixed),
        ),
        (json!([{"id":3000},{"id":99000,"name":"Audio"}]), None),
        (json!([{"id":3000},{"id":"3040","name":"Lossless"}]), None),
        (json!([{"id":3000},{"id":3040.5,"name":"Lossless"}]), None),
        (json!([{"name":"Music"}]), None),
        (json!([]), None),
        (json!(null), None),
    ];
    let rows: Vec<_> = cases.iter().enumerate().map(|(index,(categories,_))| json!({
        "guid":index.to_string(), "title":"Artist - Song [FLAC] [Music]", "labels":["Music"],
        "indexer":"Fixture", "downloadUrl":"magnet:?xt=urn:btih:fixture", "protocol":"torrent", "categories":categories
    })).collect();
    Mock::given(path("/api/v1/search"))
        .respond_with(ResponseTemplate::new(200).set_body_json(rows))
        .mount(&server)
        .await;
    let rows = Prowlarr {
        client: providers::client().unwrap(),
        base: server.uri(),
        key: "fixture".into(),
    }
    .search("Artist Song")
    .await
    .unwrap();
    assert_eq!(rows.len(), cases.len());
    for (row, (_, expected)) in rows.iter().zip(cases) {
        assert_eq!(row.attributes.media_category, expected);
        assert_eq!(row.labels, vec!["Music"]);
        if expected.is_none() {
            // Missing evidence preserves legacy serialization/fingerprints.
            assert!(serde_json::to_value(&row.attributes)
                .unwrap()
                .get("media_category")
                .is_none());
        }
    }
}

#[tokio::test]
async fn prowlarr_known_category_conflicts_cannot_be_hidden_by_unknown_ids_in_any_order() {
    let server = MockServer::start().await;
    let permutations = [
        [0, 1, 2],
        [0, 2, 1],
        [1, 0, 2],
        [1, 2, 0],
        [2, 0, 1],
        [2, 1, 0],
    ];
    let mut rows = Vec::new();
    for unknown in [
        json!({"id":99000}),
        json!({"name":"Music"}),
        json!({"id":"3040"}),
    ] {
        let categories = [json!({"id":3000}), json!({"id":5000}), unknown];
        for order in permutations {
            rows.push(json!({
                "guid":rows.len().to_string(), "title":"Artist - Song FLAC",
                "indexer":"Fixture", "downloadUrl":"magnet:?xt=urn:btih:fixture", "protocol":"torrent",
                "categories":order.map(|index|categories[index].clone())
            }));
        }
    }
    Mock::given(path("/api/v1/search"))
        .respond_with(ResponseTemplate::new(200).set_body_json(&rows))
        .mount(&server)
        .await;
    let parsed = Prowlarr {
        client: providers::client().unwrap(),
        base: server.uri(),
        key: "fixture".into(),
    }
    .search("Artist Song")
    .await
    .unwrap();
    assert_eq!(parsed.len(), rows.len());
    for row in parsed {
        assert_eq!(
            row.attributes.media_category,
            Some(ReleaseMediaCategory::Mixed)
        );
    }
}

#[tokio::test]
async fn prowlarr_uses_documented_promotion_flags_and_offset_dates_without_inventing_normal_credit()
{
    let server = MockServer::start().await;
    let rows: Vec<_> = [json!(["freeleech"]), json!(["halfleech"]), json!(["neutralleech"]), json!(["doubleupload"]), json!([])].into_iter().enumerate().map(|(id, flags)| json!({
        "guid":id.to_string(), "title":"Film", "indexer":"Test", "downloadUrl":"magnet:?xt=urn:btih:abc",
        "protocol":"torrent", "publishDate":"2026-10-22T15:00:00+08:00", "indexerFlags":flags
    })).collect();
    Mock::given(path("/api/v1/search"))
        .respond_with(ResponseTemplate::new(200).set_body_json(rows))
        .mount(&server)
        .await;
    let provider = Prowlarr {
        client: providers::client().unwrap(),
        base: server.uri(),
        key: "fixture".into(),
    };
    let rows = provider.search("Film").await.unwrap();
    assert_eq!(rows.len(), 5);
    for (row, factor) in rows.iter().zip([Some(0.), Some(0.5), Some(0.), None, None]) {
        assert_eq!(
            row.attributes.published_at.as_deref(),
            Some("2026-10-22T07:00:00+00:00")
        );
        assert_eq!(row.attributes.download_volume_factor, factor);
        assert_eq!(row.attributes.promotion_expires_at, None);
    }
}

#[test]
fn torznab_retains_zero_and_fractional_factors_and_rss_dates_and_rejects_ambiguous_dates() {
    let xml = r#"<rss xmlns:torznab="http://torznab.com/schemas/2015/feed"><channel>
        <item><title>Free</title><pubDate>Thu, 22 Oct 2026 15:00:00 +0800</pubDate><link>https://tracker.invalid/1</link><torznab:attr name="downloadvolumefactor" value="0"/></item>
        <item><title>Half</title><pubDate>2026-10-22T07:00:00Z</pubDate><link>https://tracker.invalid/2</link><torznab:attr name="downloadvolumefactor" value="0.5"/></item>
        <item><title>Unknown</title><pubDate>2026-10-22 07:00:00</pubDate><link>https://tracker.invalid/3</link><torznab:attr name="downloadvolumefactor" value="NaN"/></item>
        </channel></rss>"#;
    let rows = rss::parse(xml.as_bytes(), "https://tracker.invalid/feed", "Feed").unwrap();
    assert_eq!(rows.len(), 3);
    assert_eq!(
        rows[0].attributes,
        ReleaseAttributes {
            published_at: Some("2026-10-22T07:00:00+00:00".into()),
            download_volume_factor: Some(0.),
            promotion_expires_at: None,
            ..Default::default()
        }
    );
    assert_eq!(rows[1].attributes.download_volume_factor, Some(0.5));
    assert_eq!(rows[2].attributes, ReleaseAttributes::default());
    let legacy: Release = serde_json::from_value(json!({"guid":"1","title":"Film","indexer":"Test","download_url":"magnet:?x","size":0,"seeders":0,"protocol":"torrent"})).unwrap();
    assert_eq!(legacy.attributes, ReleaseAttributes::default());
}

#[tokio::test]
async fn tmdb_original_language_comes_from_metadata_and_stays_unknown_when_absent() {
    let server = MockServer::start().await;
    for (id, body) in [
        (42, json!({"id":42,"title":"Film","original_language":"zh"})),
        (43, json!({"id":43,"title":"Film"})),
    ] {
        Mock::given(path(format!("/movie/{id}")))
            .respond_with(ResponseTemplate::new(200).set_body_json(body))
            .mount(&server)
            .await;
    }
    let provider = Tmdb {
        client: providers::client().unwrap(),
        base: server.uri(),
        token: "fixture".into(),
    };
    assert_eq!(
        provider
            .details(42, "movie", "en")
            .await
            .unwrap()
            .original_language
            .as_deref(),
        Some("zh")
    );
    assert!(provider
        .details(43, "movie", "zh-Hans")
        .await
        .unwrap()
        .original_language
        .is_none());
}

#[tokio::test]
async fn native_sites_retain_known_factors_and_expiry_and_leave_unsupported_values_unknown() {
    let server = MockServer::start().await;
    let mut config = SiteConfig {
        id: uuid::Uuid::new_v4().to_string(),
        name: "M-Team".into(),
        url: server.uri(),
        kind: SiteKind::Mtorrent,
        ..Default::default()
    };
    let mut rows: Vec<_> = ["FREE", "_2X_FREE", "PERCENT_50", "_2X_PERCENT_50", "PERCENT_70", "NORMAL", "_2X", "UNKNOWN"].into_iter().enumerate().map(|(id, discount)| json!({
        "id":(id+1).to_string(),"name":"Film","size":"1024","createdDate":"2026-10-22T15:00:00+08:00",
        "status":{"seeders":"7","discount":discount,"discountEndTime":"2026-10-23T07:00:00Z"}
    })).collect();
    rows.push(json!({"id":"9","name":"Film","size":"1024","status":{"seeders":"7","discount":"FREE","discountEndTime":"2026-10-23 07:00:00"}}));
    rows.push(json!({
        "id":"10","name":"Alternate Film Title","size":"1024","createdDate":"2026-10-22T15:00:00+08:00",
        "imdb":"https://www.imdb.com/title/tt0000042/",
        "status":{
            "seeders":"7","discount":"NORMAL","discountEndTime":"2026-10-23T07:00:00Z",
            "promotionRule":{"discount":"PERCENT_50","endTime":"2026-10-24T07:00:00Z"}
        }
    }));
    rows.push(json!({
        "id":"11","name":"Film","size":"1024","createdDate":"2026-10-22T15:00:00+08:00",
        "imdb":"tt0000043",
        "status":{
            "seeders":"7","discount":"NORMAL",
            "promotionRule":{"discount":"_2X_FREE","endTime":"2026-10-24T07:00:00Z"},
            "mallSingleFree":{"status":"ONGOING","endDate":"2026-10-25T07:00:00Z"}
        }
    }));
    rows.push(json!({
        "id":"12","name":"Film","size":"1024","createdDate":"2026-10-22T15:00:00+08:00",
        "imdb":"https://tracker.example/title/tt0000044/",
        "status":{
            "seeders":"7","discount":"FREE","discountEndTime":"2026-10-23T07:00:00Z",
            "mallSingleFree":{"status":"EXPIRED","endDate":"2026-10-21T07:00:00Z"}
        }
    }));
    Mock::given(path("/api/torrent/search"))
        .respond_with(ResponseTemplate::new(200).set_body_json(
            json!({"code":"0","data":{"data":rows,"pageNumber":"1","totalPages":"1"}}),
        ))
        .mount(&server)
        .await;
    let site = DirectSite::new(config.clone(), Some("fixture".into())).unwrap();
    let result = site.search_page("Film", 0).await.unwrap();
    assert_eq!(result.releases.len(), 12);
    assert_eq!(
        result.releases[8].attributes,
        ReleaseAttributes {
            upload_volume_factor: Some(1.0),
            ..ReleaseAttributes::default()
        }
    );
    assert_eq!(
        result.releases[9].attributes.imdb_id.as_deref(),
        Some("tt0000042")
    );
    assert_eq!(
        result.releases[10].attributes.imdb_id.as_deref(),
        Some("tt0000043")
    );
    assert!(result.releases[11].attributes.imdb_id.is_none());
    for (row, factor) in result.releases.iter().zip([
        Some(0.),
        Some(0.),
        Some(0.5),
        Some(0.5),
        Some(0.3),
        Some(1.),
        Some(1.),
        None,
    ]) {
        assert_eq!(row.attributes.download_volume_factor, factor);
        assert_eq!(
            row.attributes.published_at.as_deref(),
            Some("2026-10-22T07:00:00+00:00")
        );
        assert_eq!(
            row.attributes.promotion_expires_at.as_deref(),
            Some("2026-10-23T07:00:00+00:00")
        );
    }
    assert_eq!(
        result.releases[9].attributes.download_volume_factor,
        Some(0.5)
    );
    assert_eq!(
        result.releases[9]
            .attributes
            .promotion_expires_at
            .as_deref(),
        Some("2026-10-24T07:00:00+00:00")
    );
    assert_eq!(
        result.releases[10].attributes.download_volume_factor,
        Some(0.)
    );
    assert_eq!(
        result.releases[10]
            .attributes
            .promotion_expires_at
            .as_deref(),
        Some("2026-10-25T07:00:00+00:00")
    );
    assert_eq!(
        result.releases[11].attributes.download_volume_factor,
        Some(0.)
    );
    assert_eq!(
        result.releases[11]
            .attributes
            .promotion_expires_at
            .as_deref(),
        Some("2026-10-23T07:00:00+00:00")
    );
    config.kind = SiteKind::TorrentLeech;
    Mock::given(path("/torrents/browse/list/query/Film")).respond_with(ResponseTemplate::new(200).set_body_json(json!({"numFound":2,"torrentList":[
        {"fid":1,"name":"Film","filename":"Film.torrent","size":1024,"seeders":7,"addedTimestamp":1792652400,"download_multiplier":"0.5"},
        {"fid":2,"name":"Film","filename":"Film.torrent","size":1024,"seeders":7,"addedTimestamp":"2026-10-22 07:00:00","download_multiplier":-1}
    ]}))).mount(&server).await;
    let site = DirectSite::new(config.clone(), Some("uid=fixture".into())).unwrap();
    let result = site.search_page("Film", 0).await.unwrap();
    assert_eq!(
        result.releases[0].attributes.published_at.as_deref(),
        Some("2026-10-22T07:00:00+00:00")
    );
    assert_eq!(
        result.releases[0].attributes.download_volume_factor,
        Some(0.5)
    );
    assert_eq!(
        result.releases[1].attributes,
        ReleaseAttributes {
            upload_volume_factor: Some(1.0),
            ..Default::default()
        }
    );
    config.kind = SiteKind::NexusPhp;
    Mock::given(path("/torrents.php"))
        .respond_with(ResponseTemplate::new(200).set_body_string(
            r#"<table class="torrents">
<tr><td class="colhead">Name</td><td class="colhead">Added</td><td class="colhead">Size</td><td class="colhead"><img alt="Seeders" src="seeders.gif"></td></tr>
<tr><td><table class="torrentname"><tr><td class="embedded">
<a href="details.php?id=1" title="Free.Film.2026.1080p">Free.Film.2026.1080p</a>
<a href="download.php?id=1">download</a>
<img class="pro_free" alt="Free" title="Free" src="pic/trans.gif"/>
<span title="2026-10-23T07:00:00Z"><font class="free">[Free]</font></span>
</td></tr></table></td>
<td><span title="2026-10-22T15:00:00+08:00">1 day</span></td><td>1.5 GiB</td><td>12</td></tr>
<tr><td><a href="details.php?id=2" title="Half.Film.2026.1080p">Half.Film.2026.1080p</a>
<a href="download.php?id=2">download</a><img class="pro_50pctdown"/></td>
<td><span title="2026-10-22 15:00:00">local</span></td><td>1 GiB</td><td>8</td></tr>
<tr><td><a href="details.php?id=3" title="Plain.Film.2026.1080p">Plain.Film.2026.1080p</a>
<a href="download.php?id=3">download</a></td>
<td><span title="2026-10-22 07:00:00">ago</span></td><td>2 GiB</td><td>4</td></tr>
<tr><td><a href="details.php?id=4" title="Bad.Expiry.2026.1080p">Bad.Expiry.2026.1080p</a>
<a href="download.php?id=4">download</a>
<span class="free" title="2026-10-23 07:00:00">Free until</span></td>
<td>1 GiB</td><td>1 GiB</td><td>3</td></tr>
</table>"#,
        ))
        .mount(&server)
        .await;
    let site = DirectSite::new(config, Some("uid=fixture".into())).unwrap();
    let result = site.search_page("Film", 0).await.unwrap();
    assert_eq!(result.releases.len(), 4);
    assert_eq!(
        result.releases[0].attributes.download_volume_factor,
        Some(0.)
    );
    assert_eq!(
        result.releases[0].attributes.published_at.as_deref(),
        Some("2026-10-22T07:00:00+00:00")
    );
    assert_eq!(
        result.releases[0]
            .attributes
            .promotion_expires_at
            .as_deref(),
        Some("2026-10-23T07:00:00+00:00")
    );
    assert_eq!(
        result.releases[1].attributes.download_volume_factor,
        Some(0.5)
    );
    assert!(result.releases[1].attributes.published_at.is_none());
    assert_eq!(result.releases[2].attributes, ReleaseAttributes::default());
    assert_eq!(result.releases[3].attributes.download_volume_factor, None);
    assert!(result.releases[3].attributes.promotion_expires_at.is_none());
}

#[tokio::test]
async fn nexusphp_and_torrentleech_expose_row_descriptions_labels_and_categories_for_filters() {
    let server = MockServer::start().await;
    let mut config = SiteConfig {
        url: server.uri(),
        name: "Fixture".into(),
        ..Default::default()
    };
    Mock::given(path("/torrents.php"))
        .respond_with(ResponseTemplate::new(200).set_body_string(
            r#"<table class="torrents">
<tr><td class="colhead">Name</td><td class="colhead">Size</td><td class="colhead"><img alt="Seeders" src="seeders.gif"></td></tr>
<tr><td class="embedded">
<a href="?cat=401"><img alt="Movies" title="Movies" /></a>
<a href="details.php?id=9" title="Labeled.Film.2026.1080p">Labeled.Film.2026.1080p</a>
<br /><font class="torrent">Chinese subtitle · remux sample</font>
<span style="background:#2f90b9">中字</span>
<img class="pro_free" alt="Free" title="Free" />
<a href="https://www.imdb.com/title/tt0000042/">IMDb</a>
<a href="https://imdb.com/title/tt0000042/">IMDb rating</a>
<a href="download.php?id=9">download</a>
</td><td>1 GiB</td><td>5</td></tr>
<tr><td class="embedded">
<a href="details.php?id=10">Another.Film.2026.1080p</a>
<a href="https://www.imdb.com/title/tt0000043/">IMDb</a>
<a href="https://www.imdb.com/title/tt0000044/">IMDb</a>
<a href="download.php?id=10">download</a>
</td><td>1 GiB</td><td>4</td></tr>
</table>"#,
        ))
        .mount(&server)
        .await;
    let site = DirectSite::new(config.clone(), Some("uid=fixture".into())).unwrap();
    let result = site.search_page("Film", 0).await.unwrap();
    assert_eq!(result.releases.len(), 2);
    assert_eq!(
        result.releases[0].attributes.imdb_id.as_deref(),
        Some("tt0000042")
    );
    assert!(result.releases[1].attributes.imdb_id.is_none());
    assert_eq!(
        result.releases[0].description,
        "Chinese subtitle · remux sample"
    );
    assert!(result.releases[0]
        .labels
        .iter()
        .any(|label| label == "Movies"));
    assert!(result.releases[0]
        .labels
        .iter()
        .any(|label| label == "中字"));
    assert!(result.releases[0]
        .labels
        .iter()
        .any(|label| label == "Free"));
    assert!(!result.releases[0]
        .labels
        .iter()
        .any(|label| label.eq_ignore_ascii_case("download")));
    server.reset().await;
    config.kind = SiteKind::TorrentLeech;
    Mock::given(path("/torrents/browse/list/query/Film"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "numFound": 2,
            "torrentList": [
                {
                    "fid": 1,
                    "name": "Film Score",
                    "filename": "Film.Score.torrent",
                    "size": 1024,
                    "seeders": 3,
                    "categoryID": 31,
                    "tags": ["Soundtrack", "Lossless"],
                    "addedTimestamp": 1792652400,
                    "download_multiplier": 1
                },
                {
                    "fid": 2,
                    "name": "Film Show",
                    "filename": "Film.Show.torrent",
                    "size": 2048,
                    "seeders": 4,
                    "categoryID": 26,
                    "imdbID": "0000046",
                    "tags": "Drama,English",
                    "addedTimestamp": 1792652400,
                    "download_multiplier": 1
                }
            ]
        })))
        .mount(&server)
        .await;
    let site = DirectSite::new(config, Some("uid=fixture".into())).unwrap();
    let result = site.search_page("Film", 0).await.unwrap();
    assert_eq!(
        result.releases[0].attributes.media_category,
        Some(ReleaseMediaCategory::Music)
    );
    assert_eq!(
        result.releases[0].labels,
        vec!["Soundtrack".to_owned(), "Lossless".to_owned()]
    );
    assert_eq!(
        result.releases[1].attributes.media_category,
        Some(ReleaseMediaCategory::Video)
    );
    assert_eq!(
        result.releases[1].attributes.imdb_id.as_deref(),
        Some("tt0000046")
    );
    assert_eq!(
        result.releases[1].attributes.upload_volume_factor,
        Some(1.0)
    );
    assert_eq!(
        result.releases[1].labels,
        vec!["Drama".to_owned(), "English".to_owned()]
    );
}

#[tokio::test]
async fn milkie_maps_api_rows_as_freeleech_with_auth_header_search() {
    let server = MockServer::start().await;
    let config = SiteConfig {
        id: uuid::Uuid::new_v4().to_string(),
        name: "Milkie".into(),
        url: server.uri(),
        kind: SiteKind::Milkie,
        ..Default::default()
    };
    Mock::given(path("/api/v1/torrents"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "torrents": [{
                "id": "abc-123",
                "releaseName": "Film.2026.1080p",
                "externals": {"imdb": "tt15239678"},
                "size": 2048,
                "seeders": 9,
                "createdAt": "2026-10-22T15:00:00+08:00"
            }]
        })))
        .mount(&server)
        .await;
    let site = DirectSite::new(config, Some("fixture-key".into())).unwrap();
    let result = site.search_page("Film", 0).await.unwrap();
    assert_eq!(result.releases.len(), 1);
    assert_eq!(result.releases[0].title, "Film.2026.1080p");
    assert_eq!(
        result.releases[0].attributes.imdb_id.as_deref(),
        Some("tt15239678")
    );
    assert_eq!(
        result.releases[0].attributes.download_volume_factor,
        Some(0.0)
    );
    assert_eq!(
        result.releases[0].attributes.published_at.as_deref(),
        Some("2026-10-22T07:00:00+00:00")
    );
    assert!(result.releases[0]
        .download_url
        .contains("/api/v1/torrents/abc-123/torrent"));
}

#[tokio::test]
async fn yema_maps_open_api_rows_with_promotion_labels_and_categories() {
    let server = MockServer::start().await;
    let config = SiteConfig {
        id: uuid::Uuid::new_v4().to_string(),
        name: "YemaPT".into(),
        url: server.uri(),
        kind: SiteKind::Yema,
        ..Default::default()
    };
    Mock::given(path("/openApi/torrent/fetchOpenTorrentList.json"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "success": true,
            "data": [{
                "id": 42,
                "showName": "Series.S01.1080p",
                "shortDesc": "Official encode",
                "fileSize": 4096,
                "seedNum": 11,
                "categoryId": 5,
                "tagList": ["3", "6"],
                "downloadPromotion": "free",
                "downloadPromotionEndTime": "2026-11-01T12:00:00+08:00",
                "listingTime": "2026-10-22T15:00:00+08:00"
            }]
        })))
        .mount(&server)
        .await;
    let site = DirectSite::new(config, Some("fixture-auth".into())).unwrap();
    let result = site
        .search_query_page(
            &ResourceQuery::Imdb {
                id: "tt1234567".into(),
                kind: ResourceMediaKind::Tv,
            },
            0,
        )
        .await
        .unwrap();
    assert_eq!(result.releases.len(), 1);
    assert_eq!(result.releases[0].title, "Series.S01.1080p");
    assert_eq!(
        result.releases[0].labels,
        vec!["官方".to_owned(), "中字".to_owned()]
    );
    assert_eq!(
        result.releases[0].attributes.media_category,
        Some(ReleaseMediaCategory::Video)
    );
    assert_eq!(
        result.releases[0].attributes.download_volume_factor,
        Some(0.0)
    );
    assert_eq!(
        result.releases[0].attributes.published_at.as_deref(),
        Some("2026-10-22T07:00:00+00:00")
    );
    assert!(result.releases[0]
        .download_url
        .contains("/openApi/torrent/generateDownloadKey.json?id=42"));
}

#[tokio::test]
async fn tnode_reads_csrf_meta_and_maps_advanced_search_rows() {
    let server = MockServer::start().await;
    let config = SiteConfig {
        id: uuid::Uuid::new_v4().to_string(),
        name: "TNode".into(),
        url: server.uri(),
        kind: SiteKind::Tnode,
        ..Default::default()
    };
    Mock::given(path("/"))
        .respond_with(ResponseTemplate::new(200).set_body_string(
            r#"<!doctype html><html><head><meta name="x-csrf-token" content="csrf-fixture"></head></html>"#,
        ))
        .mount(&server)
        .await;
    Mock::given(path("/api/torrent/advancedSearch"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "data": {
                "torrents": [{
                    "id": 77,
                    "title": "Film.2026.1080p",
                    "subtitle": "Official",
                    "size": 8192,
                    "imdb": 1234567,
                    "seeding": 5,
                    "upload_time": 1761116400,
                    "downloadRate": 0
                }]
            }
        })))
        .mount(&server)
        .await;
    let site = DirectSite::new(config, Some("uid=1; pass=PRIVATE".into())).unwrap();
    let result = site.search_page("tt1234567", 0).await.unwrap();
    assert_eq!(result.releases.len(), 1);
    assert_eq!(result.releases[0].title, "Film.2026.1080p");
    assert_eq!(
        result.releases[0].attributes.download_volume_factor,
        Some(0.0)
    );
    assert!(result.releases[0]
        .download_url
        .contains("/api/torrent/download/77"));
    assert_eq!(
        result.releases[0].attributes.imdb_id.as_deref(),
        Some("tt1234567")
    );
}

#[tokio::test]
async fn haidan_maps_isapi_rows_with_promotion_and_rejects_extra_pages() {
    let server = MockServer::start().await;
    let config = SiteConfig {
        id: uuid::Uuid::new_v4().to_string(),
        name: "HaiDan".into(),
        url: server.uri(),
        kind: SiteKind::Haidan,
        ..Default::default()
    };
    Mock::given(path("/torrents.php"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "code": 0,
            "data": {
                "9001": {
                    "name": "Film.2026.1080p",
                    "small_descr": "Official",
                    "size": "1024",
                    "seeders": "3",
                    "added": 1761116400,
                    "sp_state": "2",
                    "category": "401",
                    "url": format!("{}/download.php?id=9001", server.uri())
                }
            }
        })))
        .mount(&server)
        .await;
    let site = DirectSite::new(config.clone(), Some("uid=1; pass=PRIVATE".into())).unwrap();
    let result = site.search_page("Film", 0).await.unwrap();
    assert_eq!(result.releases.len(), 1);
    assert_eq!(result.releases[0].title, "Film.2026.1080p");
    assert_eq!(
        result.releases[0].attributes.download_volume_factor,
        Some(0.0)
    );
    assert_eq!(
        result.releases[0].attributes.media_category,
        Some(ReleaseMediaCategory::Video)
    );
    assert!(result.releases[0]
        .download_url
        .contains("/download.php?id=9001"));
    assert!(!result.has_more);
    let err = site.search_page("Film", 1).await.unwrap_err();
    assert_eq!(err.code, "site_query");
}

#[tokio::test]
async fn hddolby_maps_api_rows_with_downhash_and_promotion() {
    let server = MockServer::start().await;
    let config = SiteConfig {
        id: uuid::Uuid::new_v4().to_string(),
        name: "HDDolby".into(),
        url: server.uri(),
        kind: SiteKind::Hddolby,
        ..Default::default()
    };
    Mock::given(path("/api/v1/torrent/search"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "data": [{
                "id": 120202,
                "name": "Film.2026.1080p",
                "small_descr": "Official",
                "size": 2048,
                "seeders": 4,
                "added": "2026-10-22 15:00:00",
                "promotion_time_type": 2,
                "promotion_until": "0000-00-00 00:00:00",
                "category": 401,
                "tags": "gf;zz",
                "imdb_id": "https://www.imdb.com/title/tt0000042/",
                "downhash": "abcDEF123"
            }]
        })))
        .mount(&server)
        .await;
    let site = DirectSite::new(config, Some("fixture-key".into())).unwrap();
    let result = site.search_page("Film", 0).await.unwrap();
    assert_eq!(result.releases.len(), 1);
    assert_eq!(result.releases[0].title, "Film.2026.1080p");
    assert_eq!(
        result.releases[0].attributes.imdb_id.as_deref(),
        Some("tt0000042")
    );
    assert_eq!(
        result.releases[0].labels,
        vec!["官方".to_owned(), "中文字幕".to_owned()]
    );
    assert_eq!(
        result.releases[0].attributes.download_volume_factor,
        Some(0.0)
    );
    assert!(result.releases[0].attributes.promotion_expires_at.is_none());
    assert!(result.releases[0]
        .download_url
        .contains("/download.php?id=120202&downhash=abcDEF123"));
}

#[tokio::test]
async fn rousi_maps_peergo_rows_with_bearer_search_and_active_promotion() {
    let server = MockServer::start().await;
    let config = SiteConfig {
        id: uuid::Uuid::new_v4().to_string(),
        name: "Rousi".into(),
        url: server.uri(),
        kind: SiteKind::Rousi,
        ..Default::default()
    };
    Mock::given(path("/api/v1/torrents"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "code": 0,
            "data": {
                "torrents": [{
                    "id": "55",
                    "title": "Film.2026.1080p",
                    "subtitle": "Official",
                    "size": 4096,
                    "seeders": 2,
                    "created_at": "2026-10-22T15:00:00+08:00",
                    "category": {"slug": "movie"},
                    "promotion": {
                        "is_active": true,
                        "down_multiplier": 0,
                        "until": "2026-11-01T12:00:00+08:00"
                    }
                }]
            }
        })))
        .mount(&server)
        .await;
    let site = DirectSite::new(config, Some("fixture-token".into())).unwrap();
    let result = site.search_page("Film", 0).await.unwrap();
    assert_eq!(result.releases.len(), 1);
    assert_eq!(result.releases[0].title, "Film.2026.1080p");
    assert_eq!(
        result.releases[0].attributes.media_category,
        Some(ReleaseMediaCategory::Video)
    );
    assert_eq!(
        result.releases[0].attributes.download_volume_factor,
        Some(0.0)
    );
    assert!(result.releases[0]
        .download_url
        .contains("/api/v1/torrents/55"));
}

#[tokio::test]
async fn sunnypt_maps_mp_api_rows_with_download_token_path() {
    let server = MockServer::start().await;
    let config = SiteConfig {
        id: uuid::Uuid::new_v4().to_string(),
        name: "SunnyPT".into(),
        url: format!("{}/api/v1/mp", server.uri()),
        kind: SiteKind::Sunnypt,
        ..Default::default()
    };
    Mock::given(path("/api/v1/mp/torrents"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "code": "0",
            "data": {
                "items": [{
                    "id": "88",
                    "title": "Film.2026.1080p",
                    "subtitle": "Official",
                    "size": 1024,
                    "seeders": 6,
                    "created_at": "2026-10-22T15:00:00+08:00",
                    "media_type": "movie",
                    "imdb_id": 88,
                    "tags": ["官方"],
                    "promotion": {
                        "is_active": true,
                        "down_multiplier": 0,
                        "until": "2026-11-01T12:00:00+08:00"
                    }
                }]
            }
        })))
        .mount(&server)
        .await;
    let site = DirectSite::new(config, Some("fixture-key".into())).unwrap();
    let result = site.search_page("Film", 0).await.unwrap();
    assert_eq!(result.releases.len(), 1);
    assert_eq!(result.releases[0].title, "Film.2026.1080p");
    assert_eq!(result.releases[0].labels, vec!["官方".to_owned()]);
    assert_eq!(
        result.releases[0].attributes.download_volume_factor,
        Some(0.0)
    );
    assert!(result.releases[0]
        .download_url
        .contains("/api/v1/mp/torrents/88/download-token"));
    assert_eq!(
        result.releases[0].attributes.imdb_id.as_deref(),
        Some("tt0000088")
    );
}
