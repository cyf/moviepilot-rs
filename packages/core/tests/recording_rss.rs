//! RSS listing categories must carry normalized provider evidence before a
//! recording subscription can accept a strict automatic resource match.
use moviepilot_core::{models::ReleaseMediaCategory as Category, rss};
use wiremock::{matchers::path, Mock, MockServer, ResponseTemplate};

#[test]
fn rss_preserves_authoritative_categories_and_keeps_labels_separate() {
    let cases = [
        (
            r#"<torznab:attr name="category" value="3000"/><torznab:attr name="category" value="3040"/>"#,
            Some(Category::Music),
        ),
        (
            r#"<torznab:attr name="category" value="2000"/><torznab:attr name="category" value="5040"/>"#,
            Some(Category::Video),
        ),
        (
            r#"<torznab:attr name="category" value="1000"/><torznab:attr name="category" value="4000"/><torznab:attr name="category" value="6000"/><torznab:attr name="category" value="7000"/><torznab:attr name="category" value="8000"/>"#,
            Some(Category::Other),
        ),
        (
            r#"<torznab:attr name="category" value="3000"/><torznab:attr name="category" value="5000"/><torznab:attr name="category" value="3010"/>"#,
            Some(Category::Mixed),
        ),
        (
            r#"<torznab:attr name="category" value="3000"/><torznab:attr name="category" value="99000"/>"#,
            None,
        ),
        (
            r#"<torznab:attr name="category" value="3000"/><torznab:attr name="category" value="Music"/>"#,
            None,
        ),
        (
            r#"<torznab:attr name="category" value="3000"/><torznab:attr name="category"/>"#,
            None,
        ),
        (
            r#"<torznab:attr name="category" value="3000"/><torznab:attr name="category" value="-1"/>"#,
            None,
        ),
        (
            r#"<torznab:attr name="category" value="3000"/><torznab:attr name="category" value="18446744073709551616"/>"#,
            None,
        ),
        (r#"<torznab:attr name="category" value="Music"/>"#, None),
        ("", None),
    ];
    let items: String = cases
        .iter()
        .enumerate()
        .map(|(index, (attributes, _))| {
            format!(
                r#"<item><title>Daft Punk - One More Time FLAC 24bit 96kHz</title><guid>{index}</guid><category>Music</category><category>3000</category><link>https://tracker.invalid/{index}</link>{attributes}</item>"#
            )
        })
        .collect();
    let xml = format!(
        r#"<rss xmlns:torznab="http://torznab.com/schemas/2015/feed"><channel>{items}</channel></rss>"#
    );
    let rows = rss::parse(xml.as_bytes(), "https://tracker.invalid/feed", "Fixture").unwrap();
    assert_eq!(rows.len(), cases.len());
    for (index, (row, (_, expected))) in rows.iter().zip(cases).enumerate() {
        assert_eq!(row.attributes.media_category, expected, "case {index}");
        assert_eq!(row.labels, ["Music", "3000"]);
        assert_eq!(row.guid, index.to_string());
        if expected.is_none() {
            assert!(serde_json::to_value(&row.attributes)
                .unwrap()
                .get("media_category")
                .is_none());
        }
    }
}

#[test]
fn rss_known_category_conflicts_cannot_be_hidden_by_unknown_ids_in_any_order() {
    let permutations = [
        [0, 1, 2],
        [0, 2, 1],
        [1, 0, 2],
        [1, 2, 0],
        [2, 0, 1],
        [2, 1, 0],
    ];
    for unknown in [
        r#"<t:attr name="category" value="99000"/>"#,
        r#"<t:attr name="category"/>"#,
        r#"<t:attr name="category" value="Music"/>"#,
    ] {
        let categories = [
            r#"<t:attr name="category" value="3000"/>"#,
            r#"<t:attr name="category" value="5000"/>"#,
            unknown,
        ];
        for order in permutations {
            let attributes = order.map(|index| categories[index]).join("");
            let xml = format!(
                r#"<rss xmlns:t="http://torznab.com/schemas/2015/feed"><channel><item><title>Artist - Song FLAC</title><link>/song</link>{attributes}</item></channel></rss>"#
            );
            let rows =
                rss::parse(xml.as_bytes(), "https://tracker.invalid/feed", "Fixture").unwrap();
            assert_eq!(rows.len(), 1);
            assert_eq!(
                rows[0].attributes.media_category,
                Some(Category::Mixed),
                "A recognized conflict must survive {attributes}"
            );
        }
    }
}

#[test]
fn rss_resolves_category_namespaces_and_never_trusts_the_prefix_or_numeric_labels() {
    let xml = r#"<rss xmlns:audio="http://torznab.com/schemas/2015/feed" xmlns:torznab="https://tracker.invalid/categories"><channel>
        <item><title>Trusted alias</title><link>/1</link><audio:attr name="category" value=" 3040 "></audio:attr></item>
        <item><title>Wrong namespace</title><link>/2</link><torznab:attr name="category" value="3000"/></item>
        <item><title>Unbound prefix</title><link>/3</link><unbound:attr name="category" value="3000"/></item>
        <item><title>Unqualified attribute</title><link>/4</link><attr name="category" value="3000"/></item>
        <item><title>Numeric tracker label</title><link>/5</link><category>3000</category><category>Music</category></item>
        <item><title>Rebound prefix</title><link>/6</link><audio:attr xmlns:audio="https://tracker.invalid/categories" name="category" value="3000"/></item>
        <item><title>Namespace restored</title><link>/7</link><audio:attr name="category" value="3010"/></item>
        </channel></rss>"#;
    let rows = rss::parse(xml.as_bytes(), "https://tracker.invalid/feed", "Fixture").unwrap();
    assert_eq!(rows.len(), 7);
    for (row, expected) in rows.iter().zip([
        Some(Category::Music),
        None,
        None,
        None,
        None,
        None,
        Some(Category::Music),
    ]) {
        assert_eq!(row.attributes.media_category, expected, "{}", row.title);
    }
    assert_eq!(rows[4].labels, ["3000", "Music"]);
}

#[tokio::test]
async fn fetched_recording_feed_keeps_categories_promotion_and_download_evidence() {
    let server = MockServer::start().await;
    Mock::given(path("/feed"))
        .respond_with(ResponseTemplate::new(200).set_body_string(
            r#"<rss xmlns:t="http://torznab.com/schemas/2015/feed"><channel><item>
            <title>Daft Punk - One More Time FLAC 24bit 96kHz</title>
            <guid>recording-listing</guid><description><![CDATA[<b>Music</b>]]></description>
            <category>Lossless</category><pubDate>Thu, 22 Oct 2026 15:00:00 +0800</pubDate>
            <enclosure url="/download?id=1&amp;key=secret" type="application/x-bittorrent" length="2048"/>
            <t:attr name="category" value="3000"/><t:attr name="category" value="3040"/>
            <t:attr name="seeders" value="12"/><t:attr name="infohash" value="1111111111111111111111111111111111111111"/>
            <t:attr name="downloadvolumefactor" value="0"/>
            </item></channel></rss>"#,
        ))
        .mount(&server)
        .await;
    let rows = rss::fetch(
        &moviepilot_core::providers::client().unwrap(),
        &format!("{}/feed", server.uri()),
        "Recording feed",
        &[],
    )
    .await
    .unwrap();
    assert_eq!(rows.len(), 1);
    let row = &rows[0];
    assert_eq!(row.attributes.media_category, Some(Category::Music));
    assert_eq!(row.attributes.download_volume_factor, Some(0.));
    assert_eq!(
        row.attributes.published_at.as_deref(),
        Some("2026-10-22T07:00:00+00:00")
    );
    assert_eq!(row.description, "Music");
    assert_eq!(row.labels, ["Lossless"]);
    assert_eq!(row.seeders, 12);
    assert_eq!(row.size, 2048.);
    assert_eq!(
        row.info_hash.as_deref(),
        Some("1111111111111111111111111111111111111111")
    );
    assert_eq!(
        row.download_url,
        format!("{}/download?id=1&key=secret", server.uri())
    );
}
