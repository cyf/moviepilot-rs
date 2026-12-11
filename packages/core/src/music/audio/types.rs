use serde::{Deserialize, Serialize};
use ts_rs::TS;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum AudioEvidenceSource {
    Tag,
    Stream,
    Filename,
    Cue,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum AudioReadStatus {
    Read,
    Partial,
    Unsupported,
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum AudioTagKey {
    Title,
    Artists,
    Album,
    AlbumArtists,
    Date,
    OriginalDate,
    TrackNumber,
    TrackTotal,
    DiscNumber,
    DiscTotal,
    Version,
    Genres,
    RecordingId,
    ReleaseTrackId,
    ReleaseId,
    ReleaseGroupId,
    Isrc,
    Composers,
    Conductors,
    Performers,
    Lyricists,
    ReleaseType,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct AudioTag {
    pub key: AudioTagKey,
    pub values: Vec<String>,
    pub source: AudioEvidenceSource,
    pub tag_type: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, TS)]
pub struct AudioIdentity {
    pub recording_ids: Vec<String>,
    pub release_track_ids: Vec<String>,
    pub release_ids: Vec<String>,
    pub release_group_ids: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, TS)]
pub struct AudioPosition {
    pub numbers: Vec<u32>,
    pub totals: Vec<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum AudioContainer {
    Flac,
    Mpeg,
    Mp4,
    Wav,
    Aiff,
    Vorbis,
    Opus,
    Ape,
    Dsf,
    Dff,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum AudioCodec {
    Flac,
    Mp3,
    Aac,
    Alac,
    Pcm,
    Vorbis,
    Opus,
    Ape,
    Dsd,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum AudioQuality {
    Hires,
    Lossless,
    Lossy,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct AudioProperties {
    pub source: AudioEvidenceSource,
    pub container: AudioContainer,
    pub codec: AudioCodec,
    pub duration_ms: Option<f64>,
    pub sample_rate: Option<u32>,
    pub bit_depth: Option<u8>,
    pub bitrate_bps: Option<u32>,
    pub channels: Option<u8>,
    pub lossless: Option<bool>,
    pub quality: Option<AudioQuality>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum AudioWarningCode {
    InvalidId,
    ConflictingTags,
    TagLimit,
    ExtensionMismatch,
    CueNotSupported,
    CueInvalid,
    CueLimit,
    CueLogicalTracks,
    CueUnmatched,
    UnrecognizedCodec,
    UnsupportedTag,
    InvalidNumber,
    ProbeLimit,
    ProbeTimeout,
}

impl AudioWarningCode {
    pub fn blocks_automatic_music(self) -> bool {
        matches!(
            self,
            Self::CueNotSupported
                | Self::CueInvalid
                | Self::CueLimit
                | Self::CueLogicalTracks
                | Self::CueUnmatched
        )
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct AudioWarning {
    pub code: AudioWarningCode,
    pub field: Option<AudioTagKey>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct AudioFilenameEvidence {
    pub source: AudioEvidenceSource,
    pub name: String,
    pub directory: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum AudioCueKind {
    Image,
    Tracks,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct AudioCueFile {
    pub name: String,
    pub format: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct AudioCueTrack {
    pub number: u32,
    pub title: String,
    pub performer: Option<String>,
    pub file_index: u32,
    pub start_frames: u32,
    pub duration_frames: Option<u32>,
    pub isrc: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct AudioCue {
    pub kind: AudioCueKind,
    pub title: Option<String>,
    pub performer: Option<String>,
    pub files: Vec<AudioCueFile>,
    pub tracks: Vec<AudioCueTrack>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct AudioEvidence {
    pub parser_version: String,
    pub status: AudioReadStatus,
    pub tags: Vec<AudioTag>,
    pub identity: AudioIdentity,
    pub track: AudioPosition,
    pub disc: AudioPosition,
    pub properties: Option<AudioProperties>,
    pub warnings: Vec<AudioWarning>,
    pub filename: AudioFilenameEvidence,
    #[serde(default)]
    pub cue: Option<AudioCue>,
}
