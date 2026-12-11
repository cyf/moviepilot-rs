//! Deterministic key encoding for documents, claims, indexes, and events.

pub fn doc(collection: &str, id: &str) -> String {
    format!("doc/{collection}/{id}")
}

pub fn doc_prefix(collection: &str) -> String {
    format!("doc/{collection}/")
}

pub fn claim(key: &str) -> String {
    format!("claim/{key}")
}

pub fn meta_schema() -> &'static str {
    "schema_version"
}

pub fn meta_event_seq() -> &'static str {
    "events/next_seq"
}

pub fn event_seq(seq: u64) -> String {
    let mut key = String::from("seq/");
    key.push_str(&format!("{seq:020}"));
    key
}

pub fn event_id(event_id: &str) -> String {
    format!("id/{event_id}")
}

pub fn event_payload(seq: u64) -> String {
    format!("payload/{seq:020}")
}

pub fn webhook_receipt(id: &str) -> String {
    format!("webhook/receipt/{id}")
}

pub fn webhook_receipt_prefix() -> &'static str {
    "webhook/receipt/"
}

pub fn webhook_request(webhook_id: &str, request_id: &str) -> String {
    format!("webhook/req/{webhook_id}/{request_id}")
}

pub fn webhook_seq(seq: u64) -> String {
    format!("webhook/seq/{seq:020}")
}

/// Secondary index: acquisitions by media identity.
pub fn idx_acq_media(kind: &str, media_id: u32, acq_id: &str) -> String {
    format!("acq/media/{kind}/{media_id}/{acq_id}")
}

pub fn idx_acq_media_prefix(kind: &str, media_id: u32) -> String {
    format!("acq/media/{kind}/{media_id}/")
}

pub fn idx_acq_task(task_id: &str, acq_id: &str) -> String {
    format!("acq/task/{task_id}/{acq_id}")
}

pub fn idx_acq_task_prefix(task_id: &str) -> String {
    format!("acq/task/{task_id}/")
}

pub fn idx_dl_release(release_id: &str, task_id: &str) -> String {
    format!("dl/release/{release_id}/{task_id}")
}

pub fn idx_dl_release_prefix(release_id: &str) -> String {
    format!("dl/release/{release_id}/")
}
