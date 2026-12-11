use super::*;

fn xml(href: &str, extra: &str) -> Vec<u8> {
    format!(r#"<d:multistatus xmlns:d="DAV:"><d:response><d:href>/dav/</d:href><d:propstat><d:prop><d:resourcetype><d:collection/></d:resourcetype></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response><d:response><d:href>{href}</d:href><d:propstat><d:prop><d:getetag>"r1"</d:getetag><d:getcontentlength>12</d:getcontentlength></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat>{extra}</d:response></d:multistatus>"#).into_bytes()
}

#[test]
fn validates_parent_origin_segments_duplicates_and_envelope() {
    let base = Url::parse("https://dav.test/dav").unwrap();
    for href in [
        "https://other.test/dav/movie.txt",
        "https://user:pass@dav.test/dav/movie.txt",
        "/elsewhere/file",
        "/dav/sub/file",
        "/dav/a%2fb",
        "/dav/a%5cb",
        "/dav/%ff",
        "/dav/file?secret=1",
        "/dav/file#fragment",
    ] {
        assert!(parse(&xml(href, ""), &base, "", "rev").is_err(), "{href}");
    }
    for invalid in [
        b"<html/>".as_slice(),
        b"<multistatus>".as_slice(),
        b"<multistatus></multistatus><extra/>".as_slice(),
    ] {
        assert!(parse(invalid, &base, "", "rev").is_err());
    }
    let duplicate = xml("/dav/", "");
    assert!(parse(&duplicate, &base, "", "rev").is_err());
}

#[test]
fn uses_successful_properties_canonical_names_and_configuration_scopes() {
    let base = Url::parse("https://dav.test/dav").unwrap();
    let body = xml(
        "/dav/.notes%20%E4%B8%AD.txt",
        r#"<d:propstat><d:prop><d:resourcetype><d:collection/></d:resourcetype><d:getetag>"failed"</d:getetag></d:prop><d:status>HTTP/1.1 404 Not Found</d:status></d:propstat>"#,
    );
    let first = parse(&body, &base, "", "rev1").unwrap().remove(0);
    assert_eq!(first.public.path, ".notes 中.txt");
    assert!(first.public.hidden);
    assert!(matches!(first.public.kind, StorageEntryKind::File));
    assert_eq!(first.etag.as_deref(), Some("\"r1\""));
    assert_eq!(first.length, Some(12));
    let second = parse(&body, &base, "", "rev2").unwrap().remove(0);
    assert_ne!(first.public.revision, second.public.revision);
}

#[test]
fn remote_names_preserve_dav_semantics_and_relative_nested_hrefs() {
    let base = Url::parse("https://dav.test/dav").unwrap();
    for href in ["/dav/CON.txt", "/dav/Movie%3A%20Cut.mkv", "/dav/trailing."] {
        assert_eq!(parse(&xml(href, ""), &base, "", "rev").unwrap().len(), 1);
    }
    let body = String::from_utf8(xml("cover.png", ""))
        .unwrap()
        .replace("/dav/</d:href>", "/dav/Movies/</d:href>");
    assert_eq!(
        parse(body.as_bytes(), &base, "Movies", "rev").unwrap()[0]
            .public
            .path,
        "Movies/cover.png"
    );
}
