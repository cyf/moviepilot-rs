use moviepilot_core::{
    models::{DownloadTask, Job, RssFeed},
    music::{
        recording_acquisition::MusicRecordingAcquisitionTarget, recording_subscriptions::*,
        subscriptions::MusicSubscriptionHistoryRequest,
    },
    vault::Vault,
    AppError, Engine, Result,
};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::Duration,
};
use tempfile::{tempdir, TempDir};
use wiremock::{
    matchers::{method, path},
    Mock, MockServer, ResponseTemplate,
};

pub const RECORDING: &str = "bbbbbbbb-bbbb-bbbb-bbbb-bbbbbbbbbbbb";
pub const OTHER: &str = "aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa";
pub const LOSSY: &str = "Daft Punk - One More Time 夜曲 MP3 320kbps";
pub const HIRES: &str = "Daft Punk - One More Time 夜曲 FLAC 24bit 96kHz";
pub const BEST: &str = "Daft Punk - One More Time 夜曲 FLAC 24bit 192kHz";
pub fn hash(digit: char) -> String {
    digit.to_string().repeat(40)
}
pub fn resource(digit: char, title: &str) -> Value {
    json!({"guid":format!("https://tracker.invalid/resource/{}?passkey=private-guid",hash(digit)),"title":title,"description":"private-link-key","indexer":"Recording fixture","downloadUrl":format!("magnet:?xt=urn:btih:{}",hash(digit)),"protocol":"torrent","size":123456,"seeders":8,"categories":[{"id":3000,"name":"Audio"}]})
}
#[derive(Default)]
pub struct MemoryVault(Mutex<HashMap<String, String>>);
impl Vault for MemoryVault {
    fn get(&self, key: &str) -> Result<String> {
        self.0
            .lock()
            .unwrap()
            .get(key)
            .cloned()
            .ok_or_else(|| AppError::new("credentials", "Missing fixture credential"))
    }
    fn set(&self, key: &str, value: &str) -> Result<()> {
        self.0.lock().unwrap().insert(key.into(), value.into());
        Ok(())
    }
}
pub struct Fixture {
    pub root: TempDir,
    pub server: MockServer,
    pub engine: Arc<Engine>,
    pub vault: Arc<MemoryVault>,
    pub target: MusicRecordingAcquisitionTarget,
}
impl Fixture {
    pub fn credential(&self, key: &str) -> String {
        self.vault.get(key).unwrap()
    }

    pub async fn new() -> Self {
        let root = tempdir().unwrap();
        let server = MockServer::start().await;
        let vault = Arc::new(MemoryVault::default());
        let engine = Engine::with_vault(&root.path().join("profile"), vault.clone()).unwrap();
        let mut settings = engine.settings().unwrap();
        settings.musicbrainz_url = format!("{}/ws/2", server.uri());
        settings.prowlarr_url = server.uri();
        settings.qbittorrent_url = server.uri();
        settings.download_directory = Some("/downloads/recordings".into());
        engine.save_settings(settings).unwrap();
        engine
            .set_secret("prowlarr_key", "private-indexer")
            .unwrap();
        let password = uuid::Uuid::new_v4().simple().to_string();
        engine
            .set_secret("qbittorrent_password", &password)
            .unwrap();
        for id in [RECORDING, OTHER] {
            Mock::given(method("GET")).and(path(format!("/ws/2/recording/{id}"))).respond_with(ResponseTemplate::new(200).set_body_json(json!({"id":id,"title":"One More Time 夜曲","length":1500,"video":false,"artist-credit":[{"name":"Daft Punk","artist":{"id":"056e4f3e-d505-4dad-8ec1-d04f521cbb56","name":"Daft Punk"}}]}))).mount(&server).await;
        }
        Mock::given(method("POST"))
            .and(path("/api/v2/auth/login"))
            .respond_with(ResponseTemplate::new(200).set_body_string("Ok."))
            .with_priority(10)
            .mount(&server)
            .await;
        Mock::given(method("POST"))
            .and(path("/api/v2/torrents/add"))
            .respond_with(ResponseTemplate::new(200).set_body_string("Ok."))
            .with_priority(10)
            .mount(&server)
            .await;
        let target = engine
            .music_recording_acquisition_target(RECORDING)
            .await
            .unwrap();
        Self {
            root,
            server,
            engine,
            vault,
            target,
        }
    }
    pub fn config() -> MusicRecordingSubscriptionConfig {
        MusicRecordingSubscriptionConfig {
            enabled: true,
            ..Default::default()
        }
    }
    pub fn save(&self, config: MusicRecordingSubscriptionConfig) -> MusicRecordingSubscription {
        self.engine
            .save_music_recording_subscription(MusicRecordingSubscriptionRequest {
                id: None,
                expected_revision: None,
                target_id: self.target.id.clone(),
                config,
            })
            .unwrap()
    }
    pub fn edit(
        &self,
        sub: &MusicRecordingSubscription,
        config: MusicRecordingSubscriptionConfig,
    ) -> MusicRecordingSubscription {
        self.engine
            .save_music_recording_subscription(MusicRecordingSubscriptionRequest {
                id: Some(sub.id.clone()),
                expected_revision: Some(sub.revision.clone()),
                target_id: sub.target.id.clone(),
                config,
            })
            .unwrap()
    }
    pub async fn rows(&self, rows: Value) {
        self.delayed_rows(rows, Duration::ZERO).await;
    }
    pub async fn delayed_rows(&self, rows: Value, delay: Duration) {
        Mock::given(method("GET"))
            .and(path("/api/v1/search"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(rows)
                    .set_delay(delay),
            )
            .with_priority(1)
            .up_to_n_times(1)
            .mount(&self.server)
            .await;
    }
    pub async fn requests(&self, route: &str) -> usize {
        self.server
            .received_requests()
            .await
            .unwrap()
            .iter()
            .filter(|r| r.url.path() == route)
            .count()
    }
    pub async fn wait_requests(&self, route: &str, count: usize) {
        tokio::time::timeout(Duration::from_secs(10), async {
            while self.requests(route).await < count {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("fixture HTTP request not observed");
    }
    pub fn tasks(&self) -> Vec<DownloadTask> {
        self.engine.download_history().unwrap().tasks
    }
    pub fn runs(&self, sub: &MusicRecordingSubscription) -> MusicRecordingSubscriptionRunPage {
        self.engine
            .music_recording_subscription_runs(Some(&sub.id), 1)
            .unwrap()
    }
    pub fn history(&self) -> MusicRecordingSubscriptionHistoryPage {
        history(&self.engine)
    }
    pub fn reopen(&self) -> Arc<Engine> {
        Engine::with_vault(&self.root.path().join("profile"), self.vault.clone()).unwrap()
    }
    pub async fn feed(&self, name: &str, digit: char, category: &str) -> RssFeed {
        Mock::given(method("GET")).and(path(format!("/{name}"))).respond_with(ResponseTemplate::new(200).set_body_string(format!("<rss xmlns:torznab=\"http://torznab.com/schemas/2015/feed\"><channel><item><title>{HIRES}</title><enclosure url=\"magnet:?xt=urn:btih:{}\"/><torznab:attr name=\"seeders\" value=\"8\"/>{category}</item></channel></rss>",hash(digit)))).mount(&self.server).await;
        self.engine
            .save_rss_feed(
                RssFeed {
                    id: String::new(),
                    revision: String::new(),
                    name: name.into(),
                    enabled: true,
                    interval_minutes: 5,
                    last_run: None,
                    last_error: None,
                    auth_saved: false,
                },
                Some(&format!(
                    "{}/{name}?passkey=private-feed",
                    self.server.uri()
                )),
            )
            .unwrap();
        self.engine
            .rss_feeds()
            .unwrap()
            .into_iter()
            .find(|feed| feed.name == name)
            .unwrap()
    }
}
pub fn history(engine: &Engine) -> MusicRecordingSubscriptionHistoryPage {
    engine
        .music_recording_subscription_history(&MusicSubscriptionHistoryRequest {
            page: 1,
            query: String::new(),
        })
        .unwrap()
}
pub async fn stopped(engine: &Engine, id: &str) -> Job {
    tokio::time::timeout(Duration::from_secs(20), async {
        loop {
            let job: Job = engine.db.get("jobs", id).unwrap().unwrap();
            if !matches!(job.state.as_str(), "queued" | "running") {
                return job;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("fixture job did not settle")
}
