use crate::{AppError, Result};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use rusty_chromaprint::{Configuration, FingerprintCompressor, Fingerprinter};
use serde::Deserialize;
use std::{fs::File, path::Path, sync::Arc, time::Duration};
use symphonia::core::{
    formats::{probe::Hint, TrackType},
    io::MediaSourceStream,
};
use tokio::{
    sync::{Mutex, Semaphore},
    time::Instant,
};
use uuid::Uuid;

const URL: &str = "https://api.acoustid.org/v2/lookup";
const FINGERPRINT_SECONDS: usize = 120;
const MAX_PACKET_SAMPLES: usize = 1_048_576;
const MAX_RESPONSE: usize = 256 * 1024;
static LOOKUPS: std::sync::LazyLock<Arc<Semaphore>> =
    std::sync::LazyLock::new(|| Arc::new(Semaphore::new(2)));
static NEXT_REQUEST: Mutex<Option<Instant>> = Mutex::const_new(None);

fn error(message: &str) -> AppError {
    AppError::new("music_acoustid", message)
}

pub(super) async fn identify(snapshot: super::Snapshot, api_key: String) -> Result<Option<String>> {
    let Some(duration) = snapshot
        .file
        .evidence
        .properties
        .as_ref()
        .and_then(|properties| properties.duration_ms)
        .map(|ms| (ms / 1000.0).round())
        .filter(|seconds| (1.0..=86_400.0).contains(seconds))
    else {
        return Err(error("Audio fingerprinting requires a measured duration."));
    };
    let permit = LOOKUPS
        .clone()
        .try_acquire_owned()
        .map_err(|_| error("Audio fingerprinting is busy. Try again shortly."))?;
    let (fingerprint, _permit) = tokio::task::spawn_blocking(move || {
        super::check_source(&snapshot)?;
        let fingerprint = fingerprint(Path::new(&snapshot.file.path));
        super::check_source(&snapshot)?;
        Ok::<_, AppError>((fingerprint, permit))
    })
    .await
    .map_err(|_| error("Audio fingerprinting failed."))??;
    let Some(fingerprint) = fingerprint else {
        return Err(error("Could not fingerprint this audio file. Check that the format is supported and the file is readable."));
    };
    lookup(URL, &api_key, duration as u32, &fingerprint).await
}

fn fingerprint(path: &Path) -> Option<String> {
    let deadline = std::time::Instant::now() + Duration::from_secs(30);
    let file = File::open(path).ok()?;
    if file.metadata().ok()?.len() > 512 * 1024 * 1024 {
        return None;
    }
    let stream = MediaSourceStream::new(Box::new(file), Default::default());
    let mut format = symphonia::default::get_probe()
        .probe(&Hint::new(), stream, Default::default(), Default::default())
        .ok()?;
    let track = format.default_track(TrackType::Audio)?;
    let track_id = track.id;
    let mut decoder = symphonia::default::get_codecs()
        .make_audio_decoder(track.codec_params.as_ref()?.audio()?, &Default::default())
        .ok()?;
    let configuration = Configuration::preset_test2();
    let mut fingerprinter = Fingerprinter::new(&configuration);
    let mut sample_spec = None;
    let mut samples = Vec::<i16>::new();
    let mut remaining = 0;
    loop {
        if std::time::Instant::now() >= deadline {
            return None;
        }
        let Some(packet) = format.next_packet().ok()? else {
            break;
        };
        if packet.track_id != track_id {
            continue;
        }
        let decoded = decoder.decode(&packet).ok()?;
        let rate = decoded.spec().rate();
        let channels = decoded.spec().channels().count();
        if !(11_025..=384_000).contains(&rate) || !(1..=2).contains(&channels) {
            return None;
        }
        let spec = (rate, channels);
        match sample_spec {
            None => {
                fingerprinter.start(rate, channels as u32).ok()?;
                sample_spec = Some(spec);
                remaining = rate as usize * channels * FINGERPRINT_SECONDS;
            }
            Some(previous) if previous != spec => return None,
            Some(_) => (),
        }
        let count = decoded.samples_interleaved();
        if count > MAX_PACKET_SAMPLES {
            return None;
        }
        samples.resize(count, 0);
        decoded.copy_to_slice_interleaved(&mut samples);
        let consumed = count.min(remaining);
        fingerprinter.consume(&samples[..consumed]);
        remaining -= consumed;
        if remaining == 0 {
            break;
        }
    }
    fingerprinter.finish();
    let raw = fingerprinter.fingerprint();
    (!raw.is_empty())
        .then(|| URL_SAFE_NO_PAD.encode(FingerprintCompressor::from(&configuration).compress(raw)))
}

#[derive(Deserialize)]
struct Response {
    status: String,
    #[serde(default)]
    results: Vec<Match>,
}

#[derive(Deserialize)]
struct Match {
    score: f64,
    #[serde(default)]
    recordings: Vec<Recording>,
}

#[derive(Deserialize)]
struct Recording {
    id: String,
}

async fn lookup(
    url: &str,
    api_key: &str,
    duration: u32,
    fingerprint: &str,
) -> Result<Option<String>> {
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(10))
        .build()
        .map_err(|_| error("Could not initialize AcoustID lookup."))?;
    let request = client.post(url).form(&[
        ("client", api_key.trim()),
        ("duration", &duration.to_string()),
        ("fingerprint", fingerprint),
        ("meta", "recordingids"),
        ("format", "json"),
    ]);
    {
        let mut next = NEXT_REQUEST.lock().await;
        if let Some(deadline) = *next {
            tokio::time::sleep_until(deadline).await;
        }
        *next = Some(Instant::now() + Duration::from_millis(350));
    }
    let response = request
        .send()
        .await
        .map_err(|_| error("AcoustID lookup could not reach the service."))?;
    if !response.status().is_success() {
        return Err(error(
            "AcoustID rejected the lookup. Check the application key and try again.",
        ));
    }
    let bytes = crate::metadata::bounded_bytes(response, MAX_RESPONSE)
        .await
        .map_err(|_| error("Could not read the AcoustID response."))?;
    let response: Response = serde_json::from_slice(&bytes)
        .map_err(|_| error("AcoustID returned an invalid response."))?;
    if response.status != "ok" {
        return Err(error(
            "AcoustID rejected the lookup. Check the application key and try again.",
        ));
    }
    let mut ids = response
        .results
        .into_iter()
        .filter(|result| (0.9..=1.0).contains(&result.score))
        .flat_map(|result| result.recordings)
        .filter_map(|recording| Uuid::parse_str(&recording.id).ok())
        .filter(|id| !id.is_nil());
    let Some(first) = ids.next() else {
        return Ok(None);
    };
    Ok(ids.all(|id| id == first).then(|| first.to_string()))
}

#[cfg(test)]
#[path = "../../../tests/unit/music/recognition/acoustid.rs"]
mod tests;
