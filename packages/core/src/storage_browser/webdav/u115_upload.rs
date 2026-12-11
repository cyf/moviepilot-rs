use super::{failed, numeric, request, Session};
use crate::{
    storage_browser::{failure, transfer::check_cancelled},
    AppError, Result,
};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use hmac::{Hmac, KeyInit, Mac};
use reqwest::{
    header::{HeaderMap, HeaderValue, AUTHORIZATION, CONTENT_TYPE, DATE, ETAG},
    Method, Response, StatusCode, Url,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha1::{Digest, Sha1};
use std::{io::SeekFrom, sync::atomic::AtomicBool, time::Duration};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncSeek, AsyncSeekExt};

const PART_SIZE: u64 = 10 * 1024 * 1024;
const PREFIX_SIZE: u64 = 128 * 1024 * 1024;

#[derive(Deserialize)]
struct Callback {
    callback: String,
    callback_var: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Credential {
    access_key_id: String,
    access_key_secret: String,
    security_token: String,
    #[serde(rename = "endpoint")]
    endpoint: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Multipart {
    upload_id: String,
}

#[derive(Serialize)]
#[serde(rename = "CompleteMultipartUpload")]
struct Completion {
    #[serde(rename = "Part")]
    parts: Vec<CompletedPart>,
}

#[derive(Serialize)]
#[serde(rename_all = "PascalCase")]
struct CompletedPart {
    part_number: u64,
    #[serde(rename = "ETag")]
    etag: String,
}

struct Object {
    bucket: String,
    key: String,
    credential: Credential,
}

impl Session<'_> {
    pub(in crate::storage_browser::webdav) async fn upload(
        &self,
        path: &str,
        size: u64,
        mut source: impl AsyncRead + AsyncSeek + Unpin,
        flag: &AtomicBool,
    ) -> Result<()> {
        if size.div_ceil(PART_SIZE) > 10_000 {
            return Err(failure("storage_limit"));
        }
        let (parent, name) = path.rsplit_once('/').unwrap_or(("", path));
        let directory = self.directory(parent).await?;
        let (sha, prefix) = file_hashes(&mut source, size, flag).await?;
        self.engine.validate_storage_connection(self.config)?;
        self.ensure_upload_vacant(parent, name).await?;
        let size_text = size.to_string();
        let target = format!("U_1_{directory}");
        let mut form = vec![
            ("file_name", name.to_owned()),
            ("file_size", size_text.clone()),
            ("target", target.clone()),
            ("fileid", sha.clone()),
            ("preid", prefix),
        ];
        check_cancelled(flag)?;
        let mut initialized = self.init_upload(&form).await?;
        if matches!(numeric(&initialized["code"]), Some(700 | 701)) {
            let (start, end) = initialized["sign_check"]
                .as_str()
                .and_then(|range| range.split_once('-'))
                .and_then(|(start, end)| {
                    Some((start.parse::<u64>().ok()?, end.parse::<u64>().ok()?))
                })
                .filter(|(start, end)| start <= end && *end < size)
                .ok_or_else(failed)?;
            source.seek(SeekFrom::Start(start)).await?;
            let (proof, _) = file_hashes(&mut source, end - start + 1, flag).await?;
            form.push(("pick_code", field(&initialized, "pick_code")?.to_owned()));
            form.push(("sign_key", field(&initialized, "sign_key")?.to_owned()));
            form.push(("sign_val", proof));
            check_cancelled(flag)?;
            let verified = self.init_upload(&form).await?;
            for key in ["bucket", "object", "callback", "pick_code"] {
                if !verified[key].is_null() {
                    initialized[key] = verified[key].clone();
                }
            }
            initialized["status"] = verified["status"].clone();
        }
        if numeric(&initialized["status"]) == Some(2) {
            return Ok(());
        }
        if numeric(&initialized["status"]) != Some(1) {
            return Err(failed());
        }
        let bucket = field(&initialized, "bucket")?.to_owned();
        let key = field(&initialized, "object")?.to_owned();
        let credential = self.upload_credential().await?;
        if let Some(pick_code) = initialized["pick_code"].as_str() {
            check_cancelled(flag)?;
            let refreshed: Result<Value> = request(
                self.engine
                    .http
                    .post(self.endpoint("/open/upload/resume"))
                    .bearer_auth(&self.token)
                    .form(&[
                        ("file_size", size_text.as_str()),
                        ("target", target.as_str()),
                        ("fileid", sha.as_str()),
                        ("pick_code", pick_code),
                    ]),
            )
            .await;
            if let Ok(mut refreshed) = refreshed {
                if refreshed["callback"].is_object() {
                    initialized["callback"] = refreshed["callback"].take();
                }
            }
        }
        let callback: Callback =
            serde_json::from_value(initialized["callback"].take()).map_err(|_| failed())?;
        let object = Object {
            bucket,
            key,
            credential,
        };
        let mut upload = Upload {
            session: self,
            object,
            flag,
        };
        let initiated = upload
            .send(
                Method::POST,
                &[
                    ("encoding-type", "url"),
                    ("sequential", ""),
                    ("uploads", ""),
                ],
                HeaderMap::new(),
                None,
            )
            .await?;
        let body = super::super::bounded_body(initiated, 64 * 1024, failed()).await?;
        let multipart: Multipart =
            quick_xml::de::from_reader(body.as_slice()).map_err(|_| failed())?;
        if multipart.upload_id.is_empty() {
            return Err(failed());
        }
        source.rewind().await?;
        let mut parts = Vec::new();
        for index in 0..size.div_ceil(PART_SIZE).max(1) {
            let mut bytes = vec![0; (size - index * PART_SIZE).min(PART_SIZE) as usize];
            check_cancelled(flag)?;
            source.read_exact(&mut bytes).await?;
            let number = index + 1;
            let response = upload
                .send(
                    Method::PUT,
                    &[
                        ("partNumber", &number.to_string()),
                        ("uploadId", &multipart.upload_id),
                    ],
                    HeaderMap::new(),
                    Some(&bytes),
                )
                .await?;
            let etag = response
                .headers()
                .get(ETAG)
                .and_then(|value| value.to_str().ok())
                .filter(|value| !value.is_empty() && value.len() <= 256)
                .ok_or_else(failed)?
                .to_owned();
            parts.push(CompletedPart {
                part_number: number,
                etag,
            });
        }
        self.engine.validate_storage_connection(self.config)?;
        self.ensure_upload_vacant(parent, name).await?;
        let mut headers = HeaderMap::new();
        headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/xml"));
        headers.insert(
            "x-oss-callback",
            header(&STANDARD.encode(callback.callback))?,
        );
        headers.insert(
            "x-oss-callback-var",
            header(&STANDARD.encode(callback.callback_var))?,
        );
        headers.insert("x-oss-forbid-overwrite", HeaderValue::from_static("true"));
        let body = quick_xml::se::to_string(&Completion { parts }).map_err(|_| failed())?;
        let response = upload
            .send(
                Method::POST,
                &[("uploadId", &multipart.upload_id)],
                headers,
                Some(body.as_bytes()),
            )
            .await?;
        let body = super::super::bounded_body(response, 64 * 1024, failed()).await?;
        let result: Value = serde_json::from_slice(&body).map_err(|_| failed())?;
        if result["state"].as_bool() != Some(true) {
            return Err(failed());
        }
        Ok(())
    }

    async fn ensure_upload_vacant(&self, parent: &str, name: &str) -> Result<()> {
        if self
            .list(parent)
            .await?
            .iter()
            .any(|entry| entry.public.name.eq_ignore_ascii_case(name))
        {
            return Err(failure("storage_exists"));
        }
        Ok(())
    }

    async fn init_upload(&self, fields: &[(&str, String)]) -> Result<Value> {
        request(
            self.engine
                .http
                .post(self.endpoint("/open/upload/init"))
                .bearer_auth(&self.token)
                .form(fields),
        )
        .await
    }

    async fn upload_credential(&self) -> Result<Credential> {
        request(
            self.engine
                .http
                .get(self.endpoint("/open/upload/get_token"))
                .bearer_auth(&self.token),
        )
        .await
    }
}

fn field<'a>(value: &'a Value, key: &str) -> Result<&'a str> {
    value[key]
        .as_str()
        .filter(|value| !value.is_empty())
        .ok_or_else(failed)
}

async fn file_hashes(
    source: &mut (impl AsyncRead + Unpin),
    size: u64,
    flag: &AtomicBool,
) -> Result<(String, String)> {
    let mut remaining = size;
    let mut full = Sha1::new();
    let mut prefix = Sha1::new();
    let mut buffer = vec![0; 1024 * 1024];
    while remaining > 0 {
        check_cancelled(flag)?;
        let count = remaining.min(buffer.len() as u64) as usize;
        source.read_exact(&mut buffer[..count]).await?;
        let prefix_count = PREFIX_SIZE
            .saturating_sub(size - remaining)
            .min(count as u64);
        prefix.update(&buffer[..prefix_count as usize]);
        full.update(&buffer[..count]);
        remaining -= count as u64;
    }
    Ok((
        hex::encode_upper(full.finalize()),
        hex::encode_upper(prefix.finalize()),
    ))
}

fn header(value: &str) -> Result<HeaderValue> {
    HeaderValue::from_str(value).map_err(|_| failed())
}

impl Object {
    fn url(&self, params: &[(&str, &str)]) -> Result<Url> {
        let endpoint = if self.credential.endpoint.contains("://") {
            self.credential.endpoint.clone()
        } else {
            format!("https://{}", self.credential.endpoint)
        };
        let mut url = Url::parse(&endpoint).map_err(|_| failed())?;
        let host = url.host_str().ok_or_else(failed)?;
        if !matches!(url.scheme(), "http" | "https")
            || !host.starts_with("oss-")
            || !host.ends_with(".aliyuncs.com")
            || url.port().is_some()
            || url.path() != "/"
            || url.query().is_some()
            || url.fragment().is_some()
            || !url.username().is_empty()
            || url.password().is_some()
            || !(3..=63).contains(&self.bucket.len())
            || !self
                .bucket
                .bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
            || self.key.len() > 1024
            || self.key.chars().any(char::is_control)
            || self
                .key
                .split('/')
                .any(|part| matches!(part, "" | "." | ".."))
        {
            return Err(failed());
        }
        let bucket = format!("{}.{host}", self.bucket);
        url.set_scheme("https").map_err(|_| failed())?;
        url.set_host(Some(&bucket)).map_err(|_| failed())?;
        url.path_segments_mut()
            .map_err(|_| failed())?
            .pop_if_empty()
            .extend(self.key.split('/'));
        url.query_pairs_mut().extend_pairs(params);
        Ok(url)
    }

    fn sign(
        &self,
        method: &Method,
        params: &[(&str, &str)],
        headers: &mut HeaderMap,
    ) -> Result<()> {
        let date = chrono::Utc::now()
            .format("%a, %d %b %Y %H:%M:%S GMT")
            .to_string();
        headers.insert(DATE, header(&date)?);
        let mut security_token = header(&self.credential.security_token)?;
        security_token.set_sensitive(true);
        headers.insert("x-oss-security-token", security_token);
        let mut oss_headers: Vec<_> = headers
            .iter()
            .filter(|(key, _)| key.as_str().starts_with("x-oss-"))
            .collect();
        oss_headers.sort_unstable_by_key(|(key, _)| key.as_str());
        let content_type = headers
            .get(CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .unwrap_or_default();
        let mut signed = format!("{method}\n\n{content_type}\n{date}\n");
        for (key, value) in oss_headers {
            let value = value.to_str().map_err(|_| failed())?;
            signed.push_str(&format!("{key}:{value}\n"));
        }
        signed.push_str(&format!("/{}/{}", self.bucket, self.key));
        let mut first = true;
        for (key, value) in params.iter().filter(|(key, _)| *key != "encoding-type") {
            signed.push(if first { '?' } else { '&' });
            first = false;
            signed.push_str(key);
            if !value.is_empty() {
                signed.push('=');
                signed.push_str(value);
            }
        }
        let mut mac = Hmac::<Sha1>::new_from_slice(self.credential.access_key_secret.as_bytes())
            .map_err(|_| failed())?;
        mac.update(signed.as_bytes());
        let signature = STANDARD.encode(mac.finalize().into_bytes());
        let mut authorization = header(&format!(
            "OSS {}:{signature}",
            self.credential.access_key_id
        ))?;
        authorization.set_sensitive(true);
        headers.insert(AUTHORIZATION, authorization);
        Ok(())
    }
}

struct Upload<'a, 'engine> {
    session: &'a Session<'engine>,
    object: Object,
    flag: &'a AtomicBool,
}

impl Upload<'_, '_> {
    async fn send(
        &mut self,
        method: Method,
        params: &[(&str, &str)],
        headers: HeaderMap,
        body: Option<&[u8]>,
    ) -> Result<Response> {
        for attempt in 0..=5 {
            check_cancelled(self.flag)?;
            let url = self.object.url(params)?;
            let mut signed = headers.clone();
            self.object.sign(&method, params, &mut signed)?;
            let mut request = self
                .session
                .engine
                .http
                .request(method.clone(), url)
                .headers(signed)
                .timeout(Duration::from_secs(120));
            if let Some(bytes) = body {
                request = request.body(bytes.to_vec());
            }
            let response = super::super::transfer::send_upload(request, self.flag).await?;
            if response.status().is_success() {
                return Ok(response);
            }
            if response.status() != StatusCode::FORBIDDEN || attempt == 5 {
                break;
            }
            let body = super::super::bounded_body(response, 64 * 1024, failed()).await?;
            if !String::from_utf8_lossy(&body).contains("<Code>SecurityTokenExpired</Code>") {
                break;
            }
            self.object.credential = self.session.upload_credential().await?;
        }
        Err(AppError::new(
            "storage_remote",
            "115 could not complete the upload.",
        ))
    }
}
