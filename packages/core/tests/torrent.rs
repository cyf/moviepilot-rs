use moviepilot_core::{
    models::Release,
    torrent::{info_hash, verify, MAX_TORRENT_BYTES},
};

const TORRENT: &[u8] = b"d4:infod6:lengthi5e4:name15:A.Film.2026.mkv12:piece lengthi16e6:pieces20:12345678901234567890ee";
const HASH: &str = "016059aee685bdaf5c74839f81b7e91398ba55ac";

#[test]
fn literal_metainfo_hashes_the_original_info_bytes_and_verifies_advertised_identity() {
    // Expected hash computed independently from these literal info bytes using Node's SHA-1.
    assert_eq!(info_hash(TORRENT).unwrap(), HASH);
    let reordered = b"d4:infod4:name15:A.Film.2026.mkv6:lengthi5e12:piece lengthi16e6:pieces20:12345678901234567890ee";
    assert_ne!(info_hash(reordered).unwrap(), HASH);
    let mut release: Release = serde_json::from_value(serde_json::json!({"guid":"id","title":"A Film","indexer":"Site","download_url":"","size":5,"seeders":1,"protocol":"torrent","info_hash":HASH.to_uppercase()})).unwrap();
    assert_eq!(verify(&release, TORRENT).unwrap(), HASH);
    release.info_hash = Some("1111111111111111111111111111111111111111".into());
    assert_eq!(
        verify(&release, TORRENT).unwrap_err().code,
        "torrent_identity"
    );
}

#[test]
fn malformed_metainfo_cannot_fall_through_to_valid_single_file_or_path_lists() {
    let literal = std::str::from_utf8(TORRENT).unwrap();
    let cases = [
        literal.replace("6:lengthi5e", "5:filesi1e6:lengthi5e"),
        literal.replace("6:lengthi5e", "6:lengthi-1e"),
        literal.replace("6:lengthi5e", "6:lengthi05e"),
        literal.replace("6:lengthi5e", "6:lengthi5e6:lengthi5e"),
        literal.replace("i16e", "i0e"),
        literal.replace("i5e", "i17e"),
        literal.replace("15:A.Film.2026.mkv", "2:.."),
        literal.replace("15:A.Film.2026.mkv", "3:a/b"),
        literal.replace("15:A.Film.2026.mkv", "3:a\\b"),
        literal.replace("20:12345678901234567890", "19:1234567890123456789"),
        literal.replace("4:info", "04:info"),
        format!("{literal}e"),
        literal[..literal.len() - 1].into(),
        "d4:infod12:meta versioni2e4:name1:xee".into(),
        "d4:infod12:meta versioni2e4:name1:x12:piece lengthi16384e9:file treed1:xd0:d6:lengthi5eeeeee"
            .into(),
        "<html>Login required</html>".into(),
    ];
    for data in cases {
        assert_eq!(
            info_hash(data.as_bytes()).unwrap_err().code,
            "torrent_format",
            "{data}"
        );
    }
}

#[test]
fn multifile_validation_rejects_duplicate_and_conflicting_paths_and_bounds_resources() {
    fn file(parts: &[&str]) -> String {
        format!(
            "d6:lengthi2e4:pathl{}ee",
            parts
                .iter()
                .map(|v| format!("{}:{v}", v.len()))
                .collect::<String>()
        )
    }
    fn torrent(files: &str) -> String {
        format!(
            "d4:infod5:filesl{files}e4:name1:x12:piece lengthi16e6:pieces20:12345678901234567890ee"
        )
    }
    assert!(info_hash(
        torrent(&(file(&["Season 1", "a.mkv"]) + &file(&["Season 1", "b.mkv"]))).as_bytes()
    )
    .is_ok());
    for files in [
        file(&["..", "a.mkv"]),
        file(&["a.mkv"]) + &file(&["a.mkv"]),
        file(&["a"]) + &file(&["a", "b.mkv"]),
    ] {
        assert_eq!(
            info_hash(torrent(&files).as_bytes()).unwrap_err().code,
            "torrent_format"
        );
    }
    assert_eq!(
        info_hash(&vec![b'a'; MAX_TORRENT_BYTES + 1])
            .unwrap_err()
            .code,
        "torrent_format"
    );
    let deep = format!("{}i1e{}", "l".repeat(34), "e".repeat(34));
    assert_eq!(
        info_hash(deep.as_bytes()).unwrap_err().code,
        "torrent_format"
    );
    let nodes = format!("l{}e", "i1e".repeat(100_001));
    assert_eq!(
        info_hash(nodes.as_bytes()).unwrap_err().code,
        "torrent_format"
    );
    assert_eq!(
        info_hash(&[TORRENT.to_vec(), b"junk".to_vec()].concat())
            .unwrap_err()
            .code,
        "torrent_format"
    );
}

#[test]
fn validated_file_inventory_supports_single_files_unicode_and_utf8_path_overrides() {
    let files = moviepilot_core::torrent::files(TORRENT).unwrap();
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].path, "A.Film.2026.mkv");
    assert_eq!(files[0].length, 5);
    let unicode = "影视.S01E01.mkv";
    let payload=format!("d4:infod5:filesld6:lengthi2e4:pathl7:raw.mkve10:path.utf-8l{}:{unicode}eee4:name1:x12:piece lengthi16e6:pieces20:12345678901234567890ee",unicode.len());
    let files = moviepilot_core::torrent::files(payload.as_bytes()).unwrap();
    assert_eq!(files[0].path, format!("x/{unicode}"));
    assert_eq!(files[0].length, 2);
    let unsafe_path = payload.replace(&format!("{}:{unicode}", unicode.len()), "2:..");
    assert!(moviepilot_core::torrent::files(unsafe_path.as_bytes()).is_err());
}

#[test]
fn pure_v2_metainfo_hashes_truncated_sha256_and_lists_file_tree_paths() {
    let root = [0u8; 32];
    let mut torrent = Vec::from(
        &b"d4:infod12:meta versioni2e4:name1:x12:piece lengthi16384e9:file treed1:xd0:d6:lengthi5e11:pieces root32:"[..],
    );
    torrent.extend_from_slice(&root);
    torrent.extend_from_slice(b"eeeee");
    // Truncated SHA-256 of the literal info dictionary, computed independently.
    assert_eq!(
        info_hash(&torrent).unwrap(),
        "693bd92f1009367ac05c42480d3d6978c7ce2283"
    );
    let files = moviepilot_core::torrent::files(&torrent).unwrap();
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].path, "x");
    assert_eq!(files[0].length, 5);
    let mut tiny = Vec::from(
        &b"d4:infod12:meta versioni2e4:name1:x12:piece lengthi1024e9:file treed1:xd0:d6:lengthi5e11:pieces root32:"[..],
    );
    tiny.extend_from_slice(&root);
    tiny.extend_from_slice(b"eeeee");
    assert_eq!(info_hash(&tiny).unwrap_err().code, "torrent_format");
}
