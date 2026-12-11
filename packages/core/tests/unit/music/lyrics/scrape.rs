use super::*;

#[test]
fn synced_lyrics_use_lrc_and_rank_lyricsfile_higher() {
    let lyrics = MusicLyrics {
        provider: "lrclib".into(),
        provider_id: "1".into(),
        instrumental: false,
        plain_lyrics: Some("a".into()),
        synced_lyrics: Some("[00:01.00]a".into()),
        lyricsfile: None,
        match_score: 100,
    };
    assert_eq!(lyrics.extension(), Some(".lrc"));
    assert_eq!(lyrics.quality_rank(), 3);
    let richer = MusicLyrics {
        lyricsfile: Some("version: \"1.0\"\n".into()),
        ..lyrics
    };
    assert_eq!(richer.extension(), Some(".lrc"));
    assert_eq!(richer.quality_rank(), 4);
    let yaml_only = MusicLyrics {
        synced_lyrics: None,
        plain_lyrics: None,
        ..richer
    };
    assert_eq!(yaml_only.extension(), Some(".lyricsfile.yaml"));
}
