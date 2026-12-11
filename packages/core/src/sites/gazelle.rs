use super::*;
use crate::sites::statistics::SiteAccount;

impl DirectSite {
    async fn gazelle_api(&self, action: &str, parameters: &[(&str, &str)]) -> Result<Value> {
        let request = self
            .request(Method::GET, self.endpoint("ajax.php")?, true)?
            .query(&[("action", action)])
            .query(parameters);
        let mut body = self.json_document(self.read(request).await?).await?;
        if body["status"] != "success" || !body["response"].is_object() {
            return Err(invalid());
        }
        Ok(body["response"].take())
    }

    pub(super) async fn gazelle_search(&self, query: &str, page: u32) -> Result<SiteSearchPage> {
        let body = self
            .gazelle_api(
                "browse",
                &[("searchstr", query), ("page", &(page + 1).to_string())],
            )
            .await?;
        let groups = body["results"].as_array().ok_or_else(invalid)?;
        let max = 200;
        let mut releases = Vec::new();
        let mut seen = std::collections::HashSet::new();
        let mut truncated = false;
        for group in groups {
            let Some(group_title) = string(group, "groupName") else {
                continue;
            };
            let artist = string(group, "artist").unwrap_or_default();
            let Some(torrents) = group["torrents"].as_array() else {
                continue;
            };
            for torrent in torrents {
                let Some(id) = number(&torrent["torrentId"]).filter(|id| *id > 0) else {
                    continue;
                };
                if !seen.insert(id) {
                    continue;
                }
                if releases.len() == max {
                    truncated = true;
                    break;
                }
                let mut title = if artist.is_empty() {
                    group_title.clone()
                } else {
                    format!("{artist} - {group_title}")
                };
                let labels = ["format", "encoding", "media"]
                    .iter()
                    .filter_map(|key| string(torrent, key))
                    .collect::<Vec<_>>();
                if !labels.is_empty() {
                    title.push_str(&format!(" [{}]", labels.join(" ")));
                }
                let mut url = self.endpoint("torrents.php")?;
                url.query_pairs_mut()
                    .append_pair("action", "download")
                    .append_pair("id", &id.to_string());
                releases.push(Release {
                    guid: format!("site:{}:{id}", self.config.id),
                    title,
                    description: String::new(),
                    labels,
                    indexer: self.config.name.clone(),
                    download_url: url.to_string(),
                    size: number(&torrent["size"]).unwrap_or_default() as f64,
                    seeders: number(&torrent["seeders"])
                        .and_then(|value| value.try_into().ok())
                        .unwrap_or_default(),
                    protocol: "torrent".into(),
                    info_hash: None,
                    attributes: ReleaseAttributes {
                        published_at: string(torrent, "time").and_then(|time| {
                            let parsed =
                                chrono::NaiveDateTime::parse_from_str(&time, "%Y-%m-%d %H:%M:%S")
                                    .ok()?;
                            Some(parsed.and_utc().to_rfc3339())
                        }),
                        download_volume_factor: (torrent["isFreeleech"].as_bool() == Some(true)
                            || torrent["isNeutralLeech"].as_bool() == Some(true))
                        .then_some(0.0),
                        media_category: string(group, "category")
                            .filter(|category| category.eq_ignore_ascii_case("music"))
                            .map(|_| ReleaseMediaCategory::Music),
                        ..Default::default()
                    },
                });
            }
            if truncated {
                break;
            }
        }
        let has_more = number(&body["pages"]).is_some_and(|pages| pages > u64::from(page + 1));
        Ok(SiteSearchPage {
            releases,
            has_more,
            truncated,
        })
    }

    pub(super) async fn gazelle_statistics(&self) -> Result<SiteAccount> {
        let body = self.gazelle_api("index", &[]).await?;
        let counters = &body["userstats"];
        let ratio = counters["ratio"]
            .as_f64()
            .or_else(|| counters["ratio"].as_str()?.parse().ok());
        let unread =
            number(&body["notifications"]["messages"]).and_then(|value| value.try_into().ok());
        Ok(SiteAccount {
            user_id: number(&body["id"])
                .filter(|id| *id > 0)
                .ok_or_else(invalid)?
                .to_string(),
            username: string(&body, "username").ok_or_else(invalid)?,
            level: string(counters, "class"),
            uploaded: number(&counters["uploaded"]),
            downloaded: number(&counters["downloaded"]),
            ratio: ratio.filter(|value| value.is_finite() && *value >= 0.0),
            ratio_infinite: counters["ratio"]
                .as_str()
                .is_some_and(|value| value.eq_ignore_ascii_case("inf") || value == "∞"),
            unread_messages: unread,
            ..Default::default()
        })
    }

    pub(super) async fn gazelle_download_url(&self, mut url: url::Url) -> Result<url::Url> {
        let body = self.gazelle_api("index", &[]).await?;
        if let (Some(auth), Some(passkey)) = (string(&body, "authkey"), string(&body, "passkey")) {
            url.query_pairs_mut()
                .append_pair("authkey", &auth)
                .append_pair("torrent_pass", &passkey);
        }
        Ok(url)
    }
}

fn number(value: &Value) -> Option<u64> {
    value.as_u64().or_else(|| value.as_str()?.parse().ok())
}

fn string(value: &Value, key: &str) -> Option<String> {
    value[key]
        .as_str()
        .map(str::trim)
        .filter(|value| !value.is_empty() && value.len() <= 2048)
        .map(str::to_owned)
}
