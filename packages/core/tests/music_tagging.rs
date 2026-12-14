use lofty::{
    config::{ParseOptions, WriteOptions},
    file::{AudioFile, TaggedFileExt},
    flac::FlacFile,
    id3::v2::{Frame, Id3v2Tag, UniqueFileIdentifierFrame},
    mp4::{Atom, AtomData, AtomIdent, DataType, Ilst, Mp4File},
    mpeg::MpegFile,
    ogg::{tag::VorbisComments, OggPictureStorage, OpusFile, VorbisFile},
    picture::{Picture, PictureType},
    tag::{Accessor, ItemKey, TagExt},
};
use moviepilot_core::{
    models::Job,
    music::{organization::*, tagging::*},
    vault::Vault,
    Engine, Result,
};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    borrow::Cow,
    fs,
    io::Cursor,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use tempfile::{tempdir, TempDir};
use wiremock::{
    matchers::{method, path},
    Mock, MockServer, ResponseTemplate,
};

const GROUP: &str = "33333333-3333-4333-8333-333333333333";
const RELEASE: &str = "22222222-2222-4222-8222-222222222222";
const TRACK: &str = "44444444-4444-4444-8444-444444444444";
const RECORDING: &str = "66666666-6666-4666-8666-666666666666";
const ARTIST: &str = "77777777-7777-4777-8777-777777777777";
const PLANS: &str = "music_tagging_plans";
struct NoVault;
impl Vault for NoVault {
    fn get(&self, _: &str) -> Result<String> {
        panic!("tagging must not read credentials")
    }
    fn set(&self, _: &str, _: &str) -> Result<()> {
        panic!("tagging must not write credentials")
    }
}
fn image_bytes(color: u8) -> Vec<u8> {
    let image = image::DynamicImage::ImageRgb8(image::RgbImage::from_pixel(
        2,
        2,
        image::Rgb([color, 0, 0]),
    ));
    let mut output = Cursor::new(Vec::new());
    image
        .write_to(&mut output, image::ImageFormat::Png)
        .unwrap();
    output.into_inner()
}
fn picture(bytes: Vec<u8>, kind: PictureType) -> Picture {
    let mut picture = Picture::from_reader(&mut Cursor::new(bytes)).unwrap();
    picture.set_pic_type(kind);
    picture
}
fn fixture(format: &str) -> &'static [u8] {
    match format {
        "flac" => include_bytes!("fixtures/audio/flac-16-44100.flac"),
        "mp3" | "mp3-v23" => include_bytes!("fixtures/audio/mp3-vbr.mp3"),
        "aac" => include_bytes!("fixtures/audio/aac.m4a"),
        "alac" => include_bytes!("fixtures/audio/alac.m4a"),
        "ogg" => include_bytes!("fixtures/audio/vorbis.ogg"),
        "opus" => include_bytes!("fixtures/audio/opus.opus"),
        _ => unreachable!(),
    }
}
fn seed(path: &Path, format: &str) {
    let mut input = fs::File::open(path).unwrap();
    let options = ParseOptions::new().implicit_conversions(false);
    match format {
        "flac" => {
            let mut file = FlacFile::read_from(&mut input, options).unwrap();
            if file.vorbis_comments().is_none() {
                file.set_vorbis_comments(VorbisComments::new());
            }
            let tag = file.vorbis_comments_mut().unwrap();
            tag.insert("TITLE".into(), "Existing title".into());
            tag.insert("DATE".into(), "2024-04-01".into());
            tag.insert("X-UNRELATED".into(), "opaque value 夜".into());
            tag.insert("REPLAYGAIN_TRACK_GAIN".into(), "-4.25 dB".into());
            file.insert_picture(picture(image_bytes(10), PictureType::CoverFront), None)
                .unwrap();
            file.insert_picture(picture(image_bytes(20), PictureType::CoverBack), None)
                .unwrap();
            file.save_to_path(path, WriteOptions::new()).unwrap();
        }
        "mp3" | "mp3-v23" => {
            let mut file = MpegFile::read_from(&mut input, options).unwrap();
            if file.id3v2().is_none() {
                file.set_id3v2(Id3v2Tag::new());
            }
            let tag = file.id3v2_mut().unwrap();
            tag.set_title("Existing title".into());
            tag.insert_user_text("X-UNRELATED".into(), "opaque value 夜".into());
            tag.insert_user_text("REPLAYGAIN_TRACK_GAIN".into(), "-4.25 dB".into());
            tag.insert(Frame::UniqueFileIdentifier(UniqueFileIdentifierFrame::new(
                "https://example.invalid/opaque",
                vec![0, 1, 2, 255],
            )));
            for (color, kind) in [(10, PictureType::CoverFront), (20, PictureType::CoverBack)] {
                tag.insert(Frame::Picture(lofty::id3::v2::AttachedPictureFrame::new(
                    if format == "mp3-v23" {
                        lofty::TextEncoding::Latin1
                    } else {
                        lofty::TextEncoding::UTF8
                    },
                    picture(image_bytes(color), kind),
                )));
            }
            tag.save_to_path(path, WriteOptions::new().use_id3v23(format == "mp3-v23"))
                .unwrap();
        }
        "ogg" => {
            let mut file = VorbisFile::read_from(&mut input, options).unwrap();
            let tag = file.vorbis_comments_mut();
            tag.insert("TITLE".into(), "Existing title".into());
            tag.insert("DATE".into(), "2024-04-01".into());
            tag.insert("X-UNRELATED".into(), "opaque value 夜".into());
            tag.insert("REPLAYGAIN_TRACK_GAIN".into(), "-4.25 dB".into());
            tag.insert_picture(picture(image_bytes(10), PictureType::CoverFront), None)
                .unwrap();
            tag.insert_picture(picture(image_bytes(20), PictureType::CoverBack), None)
                .unwrap();
            file.save_to_path(path, WriteOptions::new()).unwrap();
        }
        "opus" => {
            let mut file = OpusFile::read_from(&mut input, options).unwrap();
            let tag = file.vorbis_comments_mut();
            tag.insert("TITLE".into(), "Existing title".into());
            tag.insert("DATE".into(), "2024-04-01".into());
            tag.insert("X-UNRELATED".into(), "opaque value 夜".into());
            tag.insert("REPLAYGAIN_TRACK_GAIN".into(), "-4.25 dB".into());
            tag.insert_picture(picture(image_bytes(10), PictureType::CoverFront), None)
                .unwrap();
            tag.insert_picture(picture(image_bytes(20), PictureType::CoverBack), None)
                .unwrap();
            file.save_to_path(path, WriteOptions::new()).unwrap();
        }
        "aac" | "alac" => {
            let mut file = Mp4File::read_from(&mut input, options).unwrap();
            if file.ilst().is_none() {
                file.set_ilst(Ilst::new());
            }
            let tag = file.ilst_mut().unwrap();
            tag.set_title("Existing title".into());
            tag.replace_atom(Atom::new(
                AtomIdent::Freeform {
                    mean: Cow::Borrowed("org.example"),
                    name: Cow::Borrowed("OPAQUE"),
                },
                AtomData::Unknown {
                    code: DataType::Reserved,
                    data: vec![0, 1, 2, 255],
                },
            ));
            tag.replace_atom(Atom::new(
                AtomIdent::Freeform {
                    mean: Cow::Borrowed("com.apple.iTunes"),
                    name: Cow::Borrowed("REPLAYGAIN_TRACK_GAIN"),
                },
                AtomData::UTF8("-4.25 dB".into()),
            ));
            tag.insert_picture(picture(image_bytes(10), PictureType::CoverFront));
            tag.insert_picture(picture(image_bytes(20), PictureType::CoverBack));
            tag.save_to_path(path, WriteOptions::new()).unwrap();
        }
        _ => unreachable!(),
    }
}
fn digest(path: &Path) -> String {
    hex::encode(Sha256::digest(fs::read(path).unwrap()))
}
fn unrelated(path: &Path, format: &str) -> Value {
    fn picture_proof(p: &Picture) -> String {
        format!("{p:?}/{}", hex::encode(Sha256::digest(p.data())))
    }
    let mut input = fs::File::open(path).unwrap();
    match format {
        "flac" => {
            let file =
                FlacFile::read_from(&mut input, ParseOptions::new().implicit_conversions(false))
                    .unwrap();
            let tag = file.vorbis_comments().unwrap();
            json!({"opaque":tag.get("X-UNRELATED"),"gain":tag.get("REPLAYGAIN_TRACK_GAIN"),"pictures":file.pictures().iter().map(|(p,info)|format!("{}/{info:?}",picture_proof(p))).collect::<Vec<_>>()})
        }
        "mp3" => {
            let file =
                MpegFile::read_from(&mut input, ParseOptions::new().implicit_conversions(false))
                    .unwrap();
            let tag = file.id3v2().unwrap();
            json!({"opaque":tag.get_user_text("X-UNRELATED"),"gain":tag.get_user_text("REPLAYGAIN_TRACK_GAIN"),"other_owner":tag.into_iter().filter_map(|f|if let Frame::UniqueFileIdentifier(f)=f{(f.owner=="https://example.invalid/opaque").then(||f.identifier.to_vec())}else{None}).collect::<Vec<_>>(),"pictures":tag.into_iter().filter_map(|f|if let Frame::Picture(p)=f{Some(picture_proof(&p.picture))}else{None}).collect::<Vec<_>>()})
        }
        "aac" | "alac" => {
            let file =
                Mp4File::read_from(&mut input, ParseOptions::new().implicit_conversions(false))
                    .unwrap();
            let tag = file.ilst().unwrap();
            json!({"opaque":tag.get(&AtomIdent::Freeform{mean:Cow::Borrowed("org.example"),name:Cow::Borrowed("OPAQUE")}).map(|a|format!("{a:?}")),"gain":tag.get(&AtomIdent::Freeform{mean:Cow::Borrowed("com.apple.iTunes"),name:Cow::Borrowed("REPLAYGAIN_TRACK_GAIN")}).map(|a|format!("{a:?}")),"pictures":tag.pictures().unwrap().map(picture_proof).collect::<Vec<_>>()})
        }
        "ogg" | "opus" => {
            let file = match format {
                "ogg" => {
                    let file = VorbisFile::read_from(
                        &mut input,
                        ParseOptions::new().implicit_conversions(false),
                    )
                    .unwrap();
                    let tag = file.vorbis_comments();
                    json!({"opaque":tag.get("X-UNRELATED"),"gain":tag.get("REPLAYGAIN_TRACK_GAIN"),"pictures":tag.pictures().iter().map(|(p,info)|format!("{}/{info:?}",picture_proof(p))).collect::<Vec<_>>()})
                }
                "opus" => {
                    let file = OpusFile::read_from(
                        &mut input,
                        ParseOptions::new().implicit_conversions(false),
                    )
                    .unwrap();
                    let tag = file.vorbis_comments();
                    json!({"opaque":tag.get("X-UNRELATED"),"gain":tag.get("REPLAYGAIN_TRACK_GAIN"),"pictures":tag.pictures().iter().map(|(p,info)|format!("{}/{info:?}",picture_proof(p))).collect::<Vec<_>>()})
                }
                _ => unreachable!(),
            };
            file
        }
        _ => unreachable!(),
    }
}
fn encoded_payload(path: &Path, format: &str) -> Value {
    let bytes = fs::read(path).unwrap();
    let sha = |bytes: &[u8]| hex::encode(Sha256::digest(bytes));
    match format {
        "flac" => {
            let mut offset = 4;
            let mut blocks = Vec::new();
            loop {
                let header = &bytes[offset..offset + 4];
                let length = (usize::from(header[1]) << 16)
                    | (usize::from(header[2]) << 8)
                    | usize::from(header[3]);
                if ![1, 4, 6].contains(&(header[0] & 127)) {
                    blocks.push(sha(&bytes[offset + 4..offset + 4 + length]));
                }
                offset += 4 + length;
                if header[0] & 128 != 0 {
                    break;
                }
            }
            json!([blocks, vec![sha(&bytes[offset..])]])
        }
        "mp3" => {
            let start = if bytes.starts_with(b"ID3") {
                10 + bytes[6..10]
                    .iter()
                    .fold(0usize, |s, b| (s << 7) | usize::from(*b))
            } else {
                0
            };
            json!(sha(&bytes[start..]))
        }
        "aac" | "alac" => {
            fn walk(bytes: &[u8], base: usize, out: &mut Vec<(Vec<u8>, usize, Vec<u8>)>) {
                let mut offset = 0;
                while offset < bytes.len() {
                    let length =
                        u32::from_be_bytes(bytes[offset..offset + 4].try_into().unwrap()) as usize;
                    let kind = &bytes[offset + 4..offset + 8];
                    assert!(length >= 8 && offset + length <= bytes.len());
                    let content = &bytes[offset + 8..offset + length];
                    match kind {
                        b"moov" | b"trak" | b"mdia" | b"minf" | b"stbl" => {
                            walk(content, base + offset + 8, out)
                        }
                        b"mdat" | b"stsd" | b"stts" | b"stsc" | b"stsz" | b"stco" | b"co64" => {
                            out.push((kind.to_vec(), base + offset + 8, content.to_vec()))
                        }
                        _ => {}
                    }
                    offset += length;
                }
            }
            let mut items = Vec::new();
            walk(&bytes, 0, &mut items);
            let media: Vec<_> = items
                .iter()
                .filter(|(kind, _, _)| kind == b"mdat")
                .map(|(_, start, data)| (*start, data.len()))
                .collect();
            json!(items
                .iter()
                .map(|(kind, _, data)| if kind == b"stco" || kind == b"co64" {
                    let width = if kind == b"stco" { 4 } else { 8 };
                    let offsets: Vec<_> = data[8..]
                        .chunks_exact(width)
                        .map(|chunk| {
                            let offset = if width == 4 {
                                u64::from(u32::from_be_bytes(chunk.try_into().unwrap()))
                            } else {
                                u64::from_be_bytes(chunk.try_into().unwrap())
                            } as usize;
                            let (index, (start, _)) = media
                                .iter()
                                .enumerate()
                                .find(|(_, (start, len))| {
                                    offset >= *start && offset < *start + *len
                                })
                                .expect("every chunk points inside media payload");
                            json!([index, offset - *start])
                        })
                        .collect();
                    json!([String::from_utf8_lossy(kind), offsets])
                } else {
                    json!([String::from_utf8_lossy(kind), sha(data)])
                })
                .collect::<Vec<_>>())
        }
        "ogg" | "opus" => {
            let header_packets = if format == "ogg" { 3 } else { 2 };
            json!(ogg_audio_packets(&bytes, header_packets)
                .iter()
                .map(|packet| sha(packet))
                .collect::<Vec<_>>())
        }
        _ => unreachable!(),
    }
}

fn ogg_audio_packets(bytes: &[u8], header_packets: usize) -> Vec<Vec<u8>> {
    let mut offset = 0usize;
    let mut current = Vec::new();
    let mut packets = Vec::new();
    while offset + 27 <= bytes.len() && &bytes[offset..offset + 4] == b"OggS" {
        assert_eq!(bytes[offset + 4], 0);
        let segments = usize::from(bytes[offset + 26]);
        let table_end = offset + 27 + segments;
        assert!(table_end <= bytes.len());
        let lacing = &bytes[offset + 27..table_end];
        let data_len: usize = lacing.iter().map(|value| usize::from(*value)).sum();
        let data_start = table_end;
        let data_end = data_start + data_len;
        assert!(data_end <= bytes.len());
        let mut data = &bytes[data_start..data_end];
        for length in lacing {
            let length = usize::from(*length);
            current.extend_from_slice(&data[..length]);
            data = &data[length..];
            if length < 255 {
                packets.push(std::mem::take(&mut current));
            }
        }
        offset = data_end;
    }
    assert_eq!(offset, bytes.len());
    packets.into_iter().skip(header_packets).collect()
}
fn assert_reviewed_facts(path: &Path) {
    let file = lofty::read_from_path(path).unwrap();
    let tag = file.primary_tag().unwrap();
    for (key, expected) in [
        (ItemKey::MusicBrainzRecordingId, RECORDING),
        (ItemKey::MusicBrainzTrackId, TRACK),
        (ItemKey::MusicBrainzReleaseId, RELEASE),
        (ItemKey::MusicBrainzReleaseGroupId, GROUP),
        (ItemKey::OriginalReleaseDate, "2000-02-02"),
        (ItemKey::Isrc, "USABC2400123"),
    ] {
        assert_eq!(tag.get_string(key), Some(expected), "{key:?}");
    }
    assert_eq!(tag.track(), Some(3));
    assert_eq!(tag.track_total(), Some(12));
    assert_eq!(tag.disk(), Some(1));
    let mut input = fs::File::open(path).unwrap();
    let artists: Vec<String> = match path.extension().unwrap().to_str().unwrap() {
        "flac" => FlacFile::read_from(&mut input, ParseOptions::new())
            .unwrap()
            .vorbis_comments()
            .unwrap()
            .get_all("ARTIST")
            .map(str::to_string)
            .collect(),
        "mp3" => MpegFile::read_from(&mut input, ParseOptions::new())
            .unwrap()
            .id3v2()
            .unwrap()
            .get_texts(&lofty::id3::v2::FrameId::Valid("TPE1".into()))
            .unwrap()
            .map(str::to_string)
            .collect(),
        "m4a" => Mp4File::read_from(&mut input, ParseOptions::new())
            .unwrap()
            .ilst()
            .unwrap()
            .get(&AtomIdent::Fourcc(*b"\xa9ART"))
            .unwrap()
            .data()
            .filter_map(|d| match d {
                AtomData::UTF8(v) | AtomData::UTF16(v) => Some(v.clone()),
                _ => None,
            })
            .collect(),
        "ogg" => VorbisFile::read_from(&mut input, ParseOptions::new())
            .unwrap()
            .vorbis_comments()
            .get_all("ARTIST")
            .map(str::to_string)
            .collect(),
        "opus" => OpusFile::read_from(&mut input, ParseOptions::new())
            .unwrap()
            .vorbis_comments()
            .get_all("ARTIST")
            .map(str::to_string)
            .collect(),
        _ => unreachable!(),
    };
    assert_eq!(
        artists,
        vec!["Artist A", "Artist B"],
        "{} native artist values",
        path.display()
    );
    assert_eq!(tag.get_string(ItemKey::Composer), Some("Composer"));
    assert_eq!(tag.get_string(ItemKey::Conductor), Some("Conductor"));
}
fn identity(path: &Path) -> Value {
    #[cfg(windows)]
    {
        use std::os::windows::io::AsRawHandle;
        #[repr(C)]
        #[derive(Default)]
        struct Info {
            attributes: u32,
            creation: [u32; 2],
            access: [u32; 2],
            write: [u32; 2],
            volume: u32,
            size_high: u32,
            size_low: u32,
            links: u32,
            index_high: u32,
            index_low: u32,
        }
        #[link(name = "kernel32")]
        extern "system" {
            fn GetFileInformationByHandle(handle: *mut std::ffi::c_void, info: *mut Info) -> i32;
        }
        let file = fs::File::open(path).unwrap();
        let mut info = Info::default();
        // The live file handle and C-layout output buffer are valid for the call.
        assert_ne!(
            unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) },
            0
        );
        json!([
            info.volume,
            info.index_high,
            info.index_low,
            info.attributes
        ])
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let m = fs::metadata(path).unwrap();
        json!([m.dev(), m.ino(), m.mode()])
    }
    #[cfg(not(any(unix, windows)))]
    {
        json!(fs::metadata(path).unwrap().len())
    }
}

struct Harness {
    root: TempDir,
    engine: Arc<Engine>,
    source: PathBuf,
    destination: PathBuf,
    destination_id: String,
    cover: PathBuf,
    server: MockServer,
}
impl Harness {
    async fn new(format: &str, seed_tags: bool) -> Self {
        let root = tempdir().unwrap();
        let source_root = root.path().join("downloads");
        let library = root.path().join("library");
        fs::create_dir(&source_root).unwrap();
        fs::create_dir(&library).unwrap();
        let source = source_root.join(if format == "mp3-v23" {
            "track.mp3".into()
        } else if matches!(format, "aac" | "alac") {
            format!("{format}.m4a")
        } else {
            format!("track.{format}")
        });
        fs::write(&source, fixture(format)).unwrap();
        if seed_tags {
            seed(&source, format);
        }
        let server = MockServer::start().await;
        let group = json!({"id":GROUP,"title":"Group title","first-release-date":"1998-01-01","artist-credit":[{"name":"Group Artist","artist":{"id":ARTIST,"name":"Group Artist"}}]});
        let release = json!({"id":RELEASE,"title":"Reviewed album 夜","date":"2024","release-group":{"id":GROUP},"artist-credit":[{"name":"Edition artist","artist":{"id":ARTIST,"name":"Edition artist"}}],"media":[{"position":1,"format":"CD","track-count":12,"tracks":[{"id":TRACK,"number":"3","position":3,"title":"Reviewed title 夜","length":1500,"artist-credit":[{"name":"Artist A","joinphrase":" feat. ","artist":{"id":ARTIST,"name":"Artist A"}},{"name":"Artist B","artist":{"id":RECORDING,"name":"Artist B"}}],"recording":{"id":RECORDING,"first-release-date":"2000-02-02","isrcs":["USABC2400123"],"relations":[{"type":"conductor","target-type":"artist","artist":{"id":ARTIST,"name":"Conductor"}},{"type":"instrument","target-type":"artist","attributes":["piano"],"artist":{"id":ARTIST,"name":"Pianist"}},{"type":"performance","target-type":"work","work":{"relations":[{"type":"composer","target-type":"artist","artist":{"id":ARTIST,"name":"Composer"}}]}}]}}]}]});
        for (route, body) in [
            (format!("/ws/2/release-group/{GROUP}"), group),
            (format!("/ws/2/release/{RELEASE}"), release),
        ] {
            Mock::given(method("GET"))
                .and(path(route))
                .respond_with(ResponseTemplate::new(200).set_body_json(body))
                .mount(&server)
                .await;
        }
        let engine = Engine::with_vault(&root.path().join("profile"), Arc::new(NoVault)).unwrap();
        let mut settings = engine.settings().unwrap();
        settings.musicbrainz_url = format!("{}/ws/2", server.uri());
        settings.coverart_url = server.uri();
        engine.save_settings(settings).unwrap();
        let job = engine
            .scan_music_library(source_root.to_str().unwrap())
            .await
            .unwrap();
        wait_job(&engine, &job.id).await;
        let file = engine.music_library(1).unwrap().files.remove(0);
        let review = engine
            .preview_music_recognition(&file.id, GROUP, RELEASE, TRACK)
            .await
            .unwrap();
        engine
            .confirm_music_recognition(&review.id, true, true)
            .await
            .unwrap();
        let plan = engine
            .preview_music_organization(
                vec![file.id],
                library.to_str().unwrap(),
                DEFAULT_MUSIC_NAMING_TEMPLATE,
                false,
            )
            .await
            .unwrap();
        let destination = PathBuf::from(&plan.entries[0].destination);
        let destination_id = plan.entries[0].id.clone();
        let job = engine
            .execute_music_organization(&plan.id, true)
            .await
            .unwrap();
        wait_job(&engine, &job.id).await;
        tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                if engine.music_organization_plan(&plan.id).unwrap().state
                    == MusicOrganizationState::Completed
                {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap();
        let cover = root.path().join("reviewed-cover.png");
        fs::write(&cover, image_bytes(90)).unwrap();
        Self {
            root,
            engine,
            source,
            destination,
            destination_id,
            cover,
            server,
        }
    }
    async fn preview(
        &self,
        text: MusicTagPolicy,
        cover: MusicTagPolicy,
        image: bool,
    ) -> MusicTaggingPlan {
        self.engine
            .preview_music_tagging(
                vec![self.destination_id.clone()],
                text,
                cover,
                MusicTaggingCoverSource::Local,
                image.then(|| self.cover.to_string_lossy().into_owned()),
            )
            .await
            .unwrap()
    }
    async fn execute(&self, plan: &MusicTaggingPlan) -> MusicTaggingPlan {
        let job = self
            .engine
            .execute_music_tagging(&plan.id, &plan.revision, true)
            .await
            .unwrap();
        wait_job(&self.engine, &job.id).await;
        wait_plan(&self.engine, &plan.id).await
    }
    fn restart(&mut self) {
        self.engine =
            Engine::with_vault(&self.root.path().join("profile"), Arc::new(NoVault)).unwrap();
    }
}

#[tokio::test]
async fn release_cover_is_cached_validated_frozen_and_embedded_without_source_mutation() {
    let h = Harness::new("flac", false).await;
    let remote = image_bytes(77);
    Mock::given(method("GET"))
        .and(path(format!("/release/{RELEASE}/front-500")))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("content-type", "image/png")
                .set_body_bytes(remote.clone()),
        )
        .expect(2)
        .mount(&h.server)
        .await;
    let source_bytes = fs::read(&h.source).unwrap();
    let preview = || {
        h.engine.preview_music_tagging(
            vec![h.destination_id.clone()],
            MusicTagPolicy::MissingOnly,
            MusicTagPolicy::Overwrite,
            MusicTaggingCoverSource::Release,
            None,
        )
    };
    let first = preview().await.unwrap();
    assert_eq!(first.cover_source, MusicTaggingCoverSource::Release);
    assert_eq!(
        first.cover_url.as_deref(),
        Some(format!("{}/release/{RELEASE}/front-500", h.server.uri()).as_str())
    );
    assert_eq!(first.entries[0].cover.before_count, 0);
    assert_eq!(first.entries[0].cover.after_count, 1);
    assert_eq!(
        first.entries[0].cover.digest.as_deref(),
        Some(hex::encode(Sha256::digest(&remote)).as_str())
    );
    let second = preview().await.unwrap();
    assert_eq!(
        second.entries[0].cover.digest,
        first.entries[0].cover.digest
    );
    let mut settings = h.engine.settings().unwrap();
    settings.memory_cache = false;
    h.engine.save_settings(settings).unwrap();
    let uncached = preview().await.unwrap();
    assert_eq!(
        uncached.entries[0].cover.digest,
        first.entries[0].cover.digest
    );
    let mut other: MusicOrganizationDestination = h
        .engine
        .db
        .get("music_organization_destinations", &h.destination_id)
        .unwrap()
        .unwrap();
    other.id = uuid::Uuid::new_v4().to_string();
    other.release_id = uuid::Uuid::new_v4().to_string();
    h.engine
        .db
        .put("music_organization_destinations", &other.id, &other)
        .unwrap();
    assert_eq!(
        h.engine
            .preview_music_tagging(
                vec![h.destination_id.clone(), other.id],
                MusicTagPolicy::MissingOnly,
                MusicTagPolicy::Overwrite,
                MusicTaggingCoverSource::Release,
                None,
            )
            .await
            .unwrap_err()
            .code,
        "music_tagging_cover_release"
    );
    assert_eq!(h.execute(&first).await.state, MusicTaggingState::Completed);
    assert_eq!(fs::read(&h.source).unwrap(), source_bytes);
    let tagged = lofty::read_from_path(&h.destination).unwrap();
    assert_eq!(
        tagged.primary_tag().unwrap().pictures()[0].data(),
        remote.as_slice()
    );
}
async fn wait_job(engine: &Arc<Engine>, id: &str) {
    tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            let job: Job = engine.db.get("jobs", id).unwrap().unwrap();
            if job.state != "running" {
                return;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap();
}
async fn wait_plan(engine: &Arc<Engine>, id: &str) -> MusicTaggingPlan {
    tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            let plan = engine.music_tagging_plan(id).unwrap();
            if plan.state != MusicTaggingState::Running {
                return plan;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap()
}

#[tokio::test]
async fn reviewed_native_tags_preserve_sources_pictures_and_payload_for_four_real_formats() {
    for format in ["flac", "mp3", "aac", "alac"] {
        let h = Harness::new(format, true).await;
        let source_bytes = fs::read(&h.source).unwrap();
        let original_payload = encoded_payload(&h.source, format);
        let original_unrelated = unrelated(&h.source, format);
        let source_attributes = identity(&h.source);
        let original_receipts: Vec<Value> =
            h.engine.db.list("music_organization_destinations").unwrap();
        let plan = h
            .preview(
                MusicTagPolicy::MissingOnly,
                MusicTagPolicy::MissingOnly,
                true,
            )
            .await;
        assert!(plan.entries[0].requires_write, "{format}");
        assert_eq!(plan.entries[0].cover.before_count, 2);
        assert_eq!(plan.entries[0].cover.after_count, 2);
        assert!(!plan.entries[0].changes.iter().any(|c| c.field == "title"));
        let completed = h.execute(&plan).await;
        assert_eq!(
            completed.state,
            MusicTaggingState::Completed,
            "{format}: {:?}",
            completed.job
        );
        assert_eq!(fs::read(&h.source).unwrap(), source_bytes, "{format}");
        assert_eq!(identity(&h.source), source_attributes);
        assert_ne!(digest(&h.destination), digest(&h.source));
        assert_eq!(
            encoded_payload(&h.destination, format),
            original_payload,
            "{format} payload"
        );
        assert_eq!(
            unrelated(&h.destination, format),
            original_unrelated,
            "{format} unrelated native tags and picture information"
        );
        assert_eq!(
            h.engine
                .db
                .list::<Value>("music_organization_destinations")
                .unwrap(),
            original_receipts
        );
        let next = h
            .preview(MusicTagPolicy::Overwrite, MusicTagPolicy::Overwrite, true)
            .await;
        assert!(next.entries[0].changes.iter().any(|c| c.field == "title"));
        assert!(next.entries[0].cover.replaces_all);
        assert_ne!(next.entries[0].generation, plan.entries[0].generation);
        let completed = h.execute(&next).await;
        assert_eq!(
            completed.state,
            MusicTaggingState::Completed,
            "{format}: {:?}",
            completed.job
        );
        assert_eq!(fs::read(&h.source).unwrap(), source_bytes);
        assert_eq!(identity(&h.source), source_attributes);
        assert_reviewed_facts(&h.destination);
        assert_eq!(
            encoded_payload(&h.destination, format),
            original_payload,
            "{format} overwrite payload"
        );
        let mut preserved_after = unrelated(&h.destination, format);
        let mut preserved_before = original_unrelated.clone();
        preserved_after.as_object_mut().unwrap().remove("pictures");
        preserved_before.as_object_mut().unwrap().remove("pictures");
        assert_eq!(
            preserved_after, preserved_before,
            "{format} overwrite unrelated"
        );
        assert_eq!(
            unrelated(&h.destination, format)["pictures"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
        let noop = h
            .preview(MusicTagPolicy::Overwrite, MusicTagPolicy::Overwrite, true)
            .await;
        assert!(
            !noop.entries[0].requires_write,
            "{format}: {:?}",
            noop.entries[0].changes
        );
        let before = fs::read(&h.destination).unwrap();
        let noop_identity = identity(&h.destination);
        let artifact: Value = h
            .engine
            .db
            .get("music_tagging_artifacts", &h.destination_id)
            .unwrap()
            .unwrap();
        let completed = h.execute(&noop).await;
        assert_eq!(completed.entries[0].state, MusicTaggingEntryState::Noop);
        assert_eq!(fs::read(&h.destination).unwrap(), before);
        assert_eq!(identity(&h.destination), noop_identity);
        assert_eq!(
            h.engine
                .db
                .get::<Value>("music_tagging_artifacts", &h.destination_id)
                .unwrap()
                .unwrap(),
            artifact
        );
    }
}

#[tokio::test]
async fn reviewed_ogg_and_opus_tags_preserve_audio_packets_comments_and_pictures() {
    for format in ["ogg", "opus"] {
        let h = Harness::new(format, true).await;
        let source_bytes = fs::read(&h.source).unwrap();
        let original_payload = encoded_payload(&h.destination, format);
        let original_unrelated = unrelated(&h.destination, format);
        let plan = h
            .preview(
                MusicTagPolicy::MissingOnly,
                MusicTagPolicy::MissingOnly,
                true,
            )
            .await;
        assert!(plan.entries[0].requires_write, "{format}");
        assert_eq!(plan.entries[0].cover.before_count, 2);
        assert_eq!(plan.entries[0].cover.after_count, 2);
        let completed = h.execute(&plan).await;
        assert_eq!(
            completed.state,
            MusicTaggingState::Completed,
            "{format}: {:?}",
            completed.job
        );
        assert_eq!(fs::read(&h.source).unwrap(), source_bytes, "{format}");
        assert_eq!(
            encoded_payload(&h.destination, format),
            original_payload,
            "{format} audio packets"
        );
        assert_eq!(
            unrelated(&h.destination, format),
            original_unrelated,
            "{format} unrelated comments/pictures"
        );
        assert_reviewed_facts(&h.destination);
    }
}

#[tokio::test]
async fn tags_and_covers_are_independent_and_old_generation_reviews_fail() {
    let h = Harness::new("flac", true).await;
    let original = fs::read(&h.source).unwrap();
    let tags = h
        .preview(MusicTagPolicy::Overwrite, MusicTagPolicy::Skip, false)
        .await;
    let stale = h
        .preview(MusicTagPolicy::Overwrite, MusicTagPolicy::Skip, false)
        .await;
    assert_eq!(
        tags.entries[0].cover.before_count,
        tags.entries[0].cover.after_count
    );
    assert_eq!(h.execute(&tags).await.state, MusicTaggingState::Completed);
    assert_eq!(h.execute(&stale).await.state, MusicTaggingState::Failed);
    let covers = h
        .preview(MusicTagPolicy::Skip, MusicTagPolicy::Overwrite, true)
        .await;
    assert!(covers.entries[0].changes.is_empty());
    assert!(covers.entries[0].cover.replaces_all);
    assert_eq!(h.execute(&covers).await.state, MusicTaggingState::Completed);
    assert_eq!(fs::read(&h.source).unwrap(), original);
}

#[tokio::test]
async fn consent_revision_receipts_and_changed_cover_are_checked_without_writes() {
    let h = Harness::new("flac", false).await;
    let before = fs::read(&h.destination).unwrap();
    assert!(h
        .engine
        .preview_music_tagging(
            vec![uuid::Uuid::new_v4().to_string()],
            MusicTagPolicy::Overwrite,
            MusicTagPolicy::Skip,
            MusicTaggingCoverSource::Local,
            None
        )
        .await
        .is_err());
    assert_eq!(
        h.engine
            .preview_music_tagging(
                vec![h.destination_id.clone(); 2],
                MusicTagPolicy::Overwrite,
                MusicTagPolicy::Skip,
                MusicTaggingCoverSource::Local,
                None
            )
            .await
            .unwrap_err()
            .code,
        "music_tagging_selection"
    );
    let plan = h
        .preview(MusicTagPolicy::Overwrite, MusicTagPolicy::Overwrite, true)
        .await;
    assert_eq!(
        h.engine
            .execute_music_tagging(&plan.id, &plan.revision, false)
            .await
            .unwrap_err()
            .code,
        "music_tagging_confirmation"
    );
    assert_eq!(
        h.engine
            .execute_music_tagging(&plan.id, "old revision", true)
            .await
            .unwrap_err()
            .code,
        "music_tagging_state"
    );
    fs::write(&h.cover, image_bytes(91)).unwrap();
    assert_eq!(h.execute(&plan).await.state, MusicTaggingState::Failed);
    assert_eq!(fs::read(&h.destination).unwrap(), before);
    let failed = h.engine.music_tagging_plan(&plan.id).unwrap();
    h.engine
        .discard_music_tagging(&failed.id, &failed.revision, true)
        .unwrap();
    assert_eq!(
        h.engine.music_tagging_plan(&plan.id).unwrap().state,
        MusicTaggingState::Discarded
    );
}

#[tokio::test]
async fn restart_requires_review_and_foreign_destination_is_never_overwritten() {
    let mut h = Harness::new("flac", false).await;
    let plan = h
        .preview(MusicTagPolicy::Overwrite, MusicTagPolicy::Skip, false)
        .await;
    let mut saved: Value = h.engine.db.get(PLANS, &plan.id).unwrap().unwrap();
    saved["plan"]["state"] = json!("running");
    h.engine.db.put(PLANS, &plan.id, &saved).unwrap();
    h.restart();
    let recovered = h.engine.music_tagging_plan(&plan.id).unwrap();
    assert_eq!(recovered.state, MusicTaggingState::ReviewRequired);
    assert_ne!(recovered.revision, plan.revision);
    fs::remove_file(&h.destination).unwrap();
    fs::write(&h.destination, b"foreign destination").unwrap();
    let completed = h.execute(&recovered).await;
    assert_eq!(completed.state, MusicTaggingState::Failed);
    assert_eq!(fs::read(&h.destination).unwrap(), b"foreign destination");
}

#[tokio::test]
async fn local_artwork_validation_and_explicit_skips_do_not_mutate_any_files() {
    let h = Harness::new("flac", true).await;
    let original = fs::read(&h.destination).unwrap();
    let plan = h
        .preview(MusicTagPolicy::Skip, MusicTagPolicy::Skip, false)
        .await;
    assert!(!plan.entries[0].requires_write);
    assert_eq!(h.execute(&plan).await.state, MusicTaggingState::Completed);
    assert_eq!(fs::read(&h.destination).unwrap(), original);
    fs::write(&h.cover, b"invalid image").unwrap();
    assert!(h
        .engine
        .preview_music_tagging(
            vec![h.destination_id.clone()],
            MusicTagPolicy::Skip,
            MusicTagPolicy::Overwrite,
            MusicTaggingCoverSource::Local,
            Some(h.cover.to_string_lossy().into_owned())
        )
        .await
        .is_err());
    assert_eq!(fs::read(&h.destination).unwrap(), original);
}

#[tokio::test]
async fn plain_id3v23_keeps_its_version_raw_unrelated_frames_and_audio() {
    let h = Harness::new("mp3-v23", true).await;
    let source = fs::read(&h.source).unwrap();
    assert_eq!(source[3], 3);
    let before = unrelated(&h.source, "mp3");
    let payload = encoded_payload(&h.source, "mp3");
    let plan = h
        .preview(MusicTagPolicy::Overwrite, MusicTagPolicy::Overwrite, true)
        .await;
    let result = h.execute(&plan).await;
    assert_eq!(
        result.state,
        MusicTaggingState::Completed,
        "{:?}",
        result.job
    );
    assert_eq!(fs::read(&h.destination).unwrap()[3], 3);
    assert_eq!(fs::read(&h.source).unwrap(), source);
    assert_eq!(encoded_payload(&h.destination, "mp3"), payload);
    let mut after = unrelated(&h.destination, "mp3");
    let mut before = before;
    after.as_object_mut().unwrap().remove("pictures");
    before.as_object_mut().unwrap().remove("pictures");
    assert_eq!(after, before);
    let noop = h
        .preview(MusicTagPolicy::Overwrite, MusicTagPolicy::Overwrite, true)
        .await;
    assert!(
        !noop.entries[0].requires_write,
        "{:?}",
        noop.entries[0].changes
    );
}

async fn simulate_interruption(h: &mut Harness, phase: &str, layout: &str) -> MusicTaggingPlan {
    let preview = h
        .preview(MusicTagPolicy::Overwrite, MusicTagPolicy::Overwrite, true)
        .await;
    let completed = h.execute(&preview).await;
    assert_eq!(
        completed.state,
        MusicTaggingState::Completed,
        "{:?}",
        completed.job
    );
    let mut saved: Value = h.engine.db.get(PLANS, &preview.id).unwrap().unwrap();
    let directory = PathBuf::from(
        saved["items"][0]["replacement"]["directory"]
            .as_str()
            .unwrap(),
    );
    if layout != "published" {
        fs::rename(&h.destination, directory.join("payload")).unwrap();
    }
    if layout == "before_backup" {
        fs::rename(directory.join("original"), &h.destination).unwrap();
    }
    h.engine
        .db
        .delete("music_tagging_artifacts", &h.destination_id)
        .unwrap();
    saved["items"][0]["replacement"]["phase"] = json!(phase);
    saved["plan"]["state"] = json!("running");
    saved["plan"]["can_execute"] = json!(true);
    saved["plan"]["entries"][0]["state"] = json!("replacing");
    saved["plan"]["entries"][0]["generation"] = json!(h.destination_id);
    h.engine.db.put(PLANS, &preview.id, &saved).unwrap();
    h.restart();
    let recovered = h.engine.music_tagging_plan(&preview.id).unwrap();
    assert_eq!(recovered.state, MusicTaggingState::ReviewRequired);
    recovered
}

#[tokio::test]
async fn crash_boundaries_resume_only_verified_owned_replacements_without_source_mutation() {
    for (phase, layout) in [
        ("BackupIntent", "before_backup"),
        ("BackupIntent", "gap"),
        ("BackedUp", "gap"),
        ("PublishIntent", "published"),
        ("Published", "published"),
    ] {
        let mut h = Harness::new("flac", true).await;
        let source = fs::read(&h.source).unwrap();
        let source_identity = identity(&h.source);
        let recovered = simulate_interruption(&mut h, phase, layout).await;
        assert_eq!(
            h.engine
                .execute_music_tagging(&recovered.id, &recovered.revision, false)
                .await
                .unwrap_err()
                .code,
            "music_tagging_confirmation"
        );
        let result = h.execute(&recovered).await;
        assert_eq!(
            result.state,
            MusicTaggingState::Completed,
            "{phase}/{layout}: {:?}",
            result.job
        );
        assert_reviewed_facts(&h.destination);
        assert_eq!(fs::read(&h.source).unwrap(), source);
        assert_eq!(identity(&h.source), source_identity);
    }
}

#[tokio::test]
async fn discard_restores_verified_original_after_catalog_and_cover_change_and_rejects_foreign_files(
) {
    let mut h = Harness::new("flac", true).await;
    let original = fs::read(&h.source).unwrap();
    let original_identity = identity(&h.source);
    let recovered = simulate_interruption(&mut h, "BackupIntent", "gap").await;
    let mut settings = h.engine.settings().unwrap();
    settings.musicbrainz_url = "https://catalog.example.invalid/ws/2".into();
    h.engine.save_settings(settings).unwrap();
    fs::remove_file(&h.cover).unwrap();
    h.engine
        .discard_music_tagging(&recovered.id, &recovered.revision, true)
        .unwrap();
    assert_eq!(fs::read(&h.destination).unwrap(), original);
    assert_eq!(identity(&h.destination), original_identity);
    assert_eq!(
        h.engine.music_tagging_plan(&recovered.id).unwrap().state,
        MusicTaggingState::Discarded
    );
    let mut h = Harness::new("flac", true).await;
    let recovered = simulate_interruption(&mut h, "BackedUp", "gap").await;
    fs::write(&h.destination, b"foreign file").unwrap();
    assert!(h
        .engine
        .discard_music_tagging(&recovered.id, &recovered.revision, true)
        .is_err());
    assert_eq!(fs::read(&h.destination).unwrap(), b"foreign file");
}

#[tokio::test]
async fn history_and_destination_pagination_fetch_only_twenty_selected_rows() {
    let h = Harness::new("flac", false).await;
    let plan = h
        .preview(MusicTagPolicy::Skip, MusicTagPolicy::Skip, false)
        .await;
    let saved: Value = h.engine.db.get(PLANS, &plan.id).unwrap().unwrap();
    let receipt: Value = h
        .engine
        .db
        .get("music_organization_destinations", &h.destination_id)
        .unwrap()
        .unwrap();
    for _ in 0..24 {
        let id = uuid::Uuid::new_v4().to_string();
        let mut copy = saved.clone();
        copy["plan"]["id"] = json!(id);
        h.engine.db.put(PLANS, &id, &copy).unwrap();
        let mut receipt = receipt.clone();
        receipt["id"] = json!(id);
        h.engine
            .db
            .put("music_organization_destinations", &id, &receipt)
            .unwrap();
    }
    let first = h.engine.music_tagging_plans(1).unwrap();
    let second = h.engine.music_tagging_plans(2).unwrap();
    assert_eq!(
        (
            first.total,
            first.pages,
            first.items.len(),
            second.items.len()
        ),
        (25, 2, 20, 5)
    );
    assert!(first
        .items
        .iter()
        .all(|p| second.items.iter().all(|q| p.id != q.id)));
    let first = h.engine.music_tagging_destinations(1).unwrap();
    let second = h.engine.music_tagging_destinations(2).unwrap();
    assert_eq!(
        (
            first.total,
            first.pages,
            first.items.len(),
            second.items.len()
        ),
        (25, 2, 20, 5)
    );
    assert!(first
        .items
        .iter()
        .all(|p| second.items.iter().all(|q| p.id != q.id)));
}

#[tokio::test]
async fn readonly_download_hardlink_remains_readonly_with_its_original_identity_and_bytes() {
    struct Cleanup {
        path: PathBuf,
        original: fs::Permissions,
    }
    impl Drop for Cleanup {
        fn drop(&mut self) {
            let _ = fs::set_permissions(&self.path, self.original.clone());
        }
    }
    let h = Harness::new("flac", true).await;
    let original_permissions = fs::metadata(&h.source).unwrap().permissions();
    let _cleanup = Cleanup {
        path: h.source.clone(),
        original: original_permissions.clone(),
    };
    let mut readonly = original_permissions;
    readonly.set_readonly(true);
    fs::set_permissions(&h.source, readonly).unwrap();
    let source = fs::read(&h.source).unwrap();
    let original_identity = identity(&h.source);
    let plan = h
        .preview(MusicTagPolicy::Overwrite, MusicTagPolicy::Overwrite, true)
        .await;
    let result = h.execute(&plan).await;
    assert_eq!(
        result.state,
        MusicTaggingState::Completed,
        "{:?}",
        result.job
    );
    assert_eq!(fs::read(&h.source).unwrap(), source);
    assert_eq!(identity(&h.source), original_identity);
    assert!(fs::metadata(&h.source).unwrap().permissions().readonly());
    assert_ne!(identity(&h.destination), original_identity);
}
