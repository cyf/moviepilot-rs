use super::*;

fn atom(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
    [(body.len() as u32 + 8).to_be_bytes().as_slice(), kind, body].concat()
}
fn fixture(padding: usize, width: usize, offset: u64, media_first: bool) -> Vec<u8> {
    let ftyp = atom(b"ftyp", b"M4A \0\0\0\0M4A ");
    let entry = if width == 4 {
        (offset as u32).to_be_bytes().to_vec()
    } else {
        offset.to_be_bytes().to_vec()
    };
    let table = atom(
        if width == 4 { b"stco" } else { b"co64" },
        &[&[0u8; 4][..], &1u32.to_be_bytes(), &entry].concat(),
    );
    let mut movie = table;
    for kind in [b"stbl", b"minf", b"mdia", b"trak"] {
        movie = atom(kind, &movie);
    }
    movie.extend(atom(b"udta", &vec![0; padding]));
    let moov = atom(b"moov", &movie);
    let mdat = atom(b"mdat", b"EXACT AUDIO PAYLOAD");
    if media_first {
        [ftyp, mdat, moov].concat()
    } else {
        [ftyp, moov, mdat].concat()
    }
}
fn with_real_offset(padding: usize, width: usize, media_first: bool) -> Vec<u8> {
    let bytes = fixture(padding, width, 0, media_first);
    let start = layout(&bytes).unwrap().media[0].0;
    fixture(padding, width, start as u64 + 3, media_first)
}

#[test]
fn tagless_stco_and_co64_references_survive_metadata_growth() {
    for width in [4, 8] {
        let before = with_real_offset(0, width, false);
        let expected = with_real_offset(51, width, false);
        let offset = layout(&before).unwrap().tables[0].offsets[0];
        let mut after = fixture(51, width, offset, false);
        let changes = repairs(&before, &after, &AtomicBool::new(false)).unwrap();
        assert!(!changes.is_empty());
        for (position, bytes) in changes {
            after[position..position + bytes.len()].copy_from_slice(&bytes);
        }
        assert_eq!(after, expected);
        assert!(repairs(&before, &expected, &AtomicBool::new(false)).is_ok());
    }
}

#[test]
fn unchanged_media_positions_need_no_repair_and_corruption_is_rejected() {
    let before = with_real_offset(0, 4, true);
    let after = with_real_offset(51, 4, true);
    assert!(repairs(&before, &after, &AtomicBool::new(false))
        .unwrap()
        .is_empty());
    let mut corrupt = after.clone();
    let media = layout(&corrupt).unwrap().media[0].0;
    corrupt[media] ^= 1;
    assert!(repairs(&before, &corrupt, &AtomicBool::new(false)).is_err());
    let mut corrupt = after;
    let table = layout(&corrupt).unwrap().tables[0].position;
    corrupt[table..table + 4].copy_from_slice(&1u32.to_be_bytes());
    assert!(repairs(&before, &corrupt, &AtomicBool::new(false)).is_err());
}

#[test]
fn repair_uses_the_prepared_stage_identity_and_never_writes_a_source_hardlink() {
    use crate::music::organization::journal::identity;

    let directory = tempfile::tempdir().unwrap();
    let original = directory.path().join("original.m4a");
    let staged = directory.path().join("stage.m4a");
    let before = with_real_offset(0, 4, false);
    let expected = with_real_offset(51, 4, false);
    let old_offset = layout(&before).unwrap().tables[0].offsets[0];
    let after = fixture(51, 4, old_offset, false);
    fs::write(&original, &before).unwrap();
    fs::write(&staged, &after).unwrap();
    let source_identity = identity(&original).unwrap();
    let stage_identity = identity(&staged).unwrap();
    let flag = AtomicBool::new(false);
    repair(&original, &staged, &flag, &stage_identity, &source_identity).unwrap();
    assert_eq!(fs::read(&staged).unwrap(), expected);
    assert_eq!(fs::read(&original).unwrap(), before);

    fs::rename(&staged, directory.path().join("retained-stage.m4a")).unwrap();
    fs::hard_link(&original, &staged).unwrap();
    for supplied in [&stage_identity, &source_identity] {
        assert_eq!(
            repair(&original, &staged, &flag, supplied, &source_identity)
                .unwrap_err()
                .code,
            "music_tagging_journal"
        );
        assert_eq!(fs::read(&original).unwrap(), before);
    }
    fs::remove_file(&staged).unwrap();
    fs::write(&staged, &after).unwrap();
    assert_eq!(
        repair(&original, &staged, &flag, &stage_identity, &source_identity)
            .unwrap_err()
            .code,
        "music_tagging_journal"
    );
    assert_eq!(fs::read(&staged).unwrap(), after);
    assert_eq!(fs::read(&original).unwrap(), before);
}
