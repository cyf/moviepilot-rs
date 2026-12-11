use super::parse;

#[test]
fn atom_entries_use_link_href_and_enclosure() {
    let xml = br#"<?xml version="1.0"?>
<feed xmlns="http://www.w3.org/2005/Atom">
  <title>Tracker</title>
  <entry>
    <title> A &amp; B&#x21; </title>
    <id>atom-1</id>
    <updated>2026-10-21T12:00:00Z</updated>
    <summary>English release</summary>
    <category term="Movies"/>
    <link rel="alternate" href="https://tracker.example/details/1"/>
    <link rel="enclosure" type="application/x-bittorrent" length="1234" href="magnet:?xt=urn:btih:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"/>
  </entry>
</feed>"#;
    let rows = parse(xml, "https://tracker.example/atom", "Atom").unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].title, "A & B!");
    assert_eq!(rows[0].guid, "atom-1");
    assert_eq!(rows[0].size, 1234.);
    assert_eq!(
        rows[0].download_url,
        "magnet:?xt=urn:btih:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
    );
    assert_eq!(rows[0].labels, vec!["Movies".to_string()]);
    assert!(rows[0].description.contains("English"));
    assert!(rows[0].attributes.published_at.is_some());
}

#[test]
fn atom_relative_links_resolve_against_the_feed_base() {
    let xml = br#"<feed>
  <entry>
    <title>Relative</title>
    <id>r1</id>
    <link href="/download/1.torrent" rel="enclosure" type="application/x-bittorrent"/>
  </entry>
</feed>"#;
    let rows = parse(xml, "https://tracker.example/feeds/atom", "Atom").unwrap();
    assert_eq!(
        rows[0].download_url,
        "https://tracker.example/download/1.torrent"
    );
}
