//! Account reads use the same authenticated, redirect-free transport as search.
use super::DirectSite;
use crate::{
    models::SiteKind,
    sites::statistics::{failure, parse, SeedingSample, SiteAccount},
    Result,
};
use reqwest::Method;
use serde_json::{json, Value};
use sha2::Digest;
use std::collections::HashSet;
#[path = "messages_fetch.rs"]
mod messages;
#[path = "nexus_fetch.rs"]
mod nexus;

impl DirectSite {
    async fn statistics_json(&self, path: &str, parameters: Value, form: bool) -> Result<Value> {
        let request = self.request(Method::POST, self.endpoint(path)?, true)?;
        let request = if form {
            request.form(
                &parameters
                    .as_object()
                    .ok_or_else(|| failure("site_statistics_response"))?
                    .iter()
                    .map(|(key, value)| {
                        (
                            key.clone(),
                            value
                                .as_str()
                                .map(str::to_owned)
                                .unwrap_or_else(|| value.to_string()),
                        )
                    })
                    .collect::<Vec<_>>(),
            )
        } else {
            request.json(&parameters)
        };
        self.json(self.read(request).await?).await
    }
    async fn statistics_get_json(&self, url: url::Url) -> Result<Value> {
        if !url.username().is_empty() || url.password().is_some() || url.fragment().is_some() {
            return Err(failure("site_statistics_response"));
        }
        // Same-origin for most adapters; HDDolby may use the api.<domain> host.
        if url.origin() != self.base.origin() && self.config.kind != SiteKind::Hddolby {
            return Err(failure("site_statistics_response"));
        }
        if self.config.kind == SiteKind::Hddolby && url.origin() != self.base.origin() {
            let base_host = self.base.host_str().unwrap_or_default();
            let api_host = url.host_str().unwrap_or_default();
            let expected = base_host
                .strip_prefix("api.")
                .map(|value| format!("api.{value}"))
                .unwrap_or_else(|| format!("api.{base_host}"));
            if api_host != expected || url.scheme() != self.base.scheme() {
                return Err(failure("site_statistics_response"));
            }
        }
        self.json_document(self.read(self.request(Method::GET, url, true)?).await?)
            .await
    }
    fn hddolby_api_url(&self, path: &str) -> Result<url::Url> {
        let host = self
            .base
            .host_str()
            .filter(|value| !value.is_empty())
            .ok_or_else(|| failure("site_statistics_response"))?;
        // Loopback fixtures keep account APIs on the configured site origin.
        if host == "localhost" || host.parse::<std::net::IpAddr>().is_ok() {
            return self
                .endpoint(path)
                .map_err(|_| failure("site_statistics_response"));
        }
        let api_host = host
            .strip_prefix("api.")
            .map(|value| format!("api.{value}"))
            .unwrap_or_else(|| format!("api.{host}"));
        if api_host.len() > 253
            || api_host
                .chars()
                .any(|c| !(c.is_ascii_alphanumeric() || c == '.' || c == '-'))
        {
            return Err(failure("site_statistics_response"));
        }
        url::Url::parse(&format!("{}://{api_host}/{path}", self.base.scheme()))
            .map_err(|_| failure("site_statistics_response"))
    }
    async fn statistics_html(&self, url: url::Url) -> Result<String> {
        if url.origin() != self.base.origin()
            || !url.username().is_empty()
            || url.password().is_some()
            || url.fragment().is_some()
        {
            return Err(failure("site_statistics_response"));
        }
        let mut request = self.request(Method::GET, url, true)?;
        if crate::sites::statistics::nexus::template(&self.config)
            == crate::models::NexusAccountTemplate::Pterclub
        {
            request = request
                .header(
                    "Accept",
                    "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8",
                )
                .header("Accept-Language", "zh-CN,zh;q=0.9,en;q=0.8")
                .header("Sec-Fetch-Dest", "document")
                .header("Sec-Fetch-Mode", "navigate")
                .header("Sec-Fetch-Site", "same-origin");
        }
        self.html_document(self.read(request).await?).await
    }
    pub(super) async fn statistics(&self) -> Result<SiteAccount> {
        if self
            .credential
            .as_ref()
            .is_none_or(|value| value.is_empty())
        {
            return Err(failure("credentials"));
        }
        // HaiDan and Milkie account statistics are unsupported.
        if matches!(self.config.kind, SiteKind::Milkie | SiteKind::Haidan) {
            return Err(failure("site_statistics_unsupported"));
        }
        if self.config.kind == SiteKind::Gazelle {
            return self.gazelle_statistics().await;
        }
        if self.config.kind == SiteKind::Unit3d {
            return self.unit3d_statistics().await;
        }
        if self.config.kind == SiteKind::Iptorrents {
            return self.ipt_statistics().await;
        }
        if self.config.kind == SiteKind::Mtorrent {
            let value = self
                .statistics_json("api/member/profile", json!({}), true)
                .await?;
            let mut account = parse::mteam(&value["data"])?;
            match self.statistics_mteam_seeding(&account.user_id).await {
                Ok((samples, complete, seeders, leechers)) => {
                    parse::set_seeding(&mut account, samples, complete)?;
                    if !complete {
                        account.seeding_error = Some("site_statistics_incomplete".into());
                    }
                    account.seeding = seeders.or(account.seeding);
                    account.seeding_summary = seeders.is_some();
                    account.leeching = leechers;
                }
                Err(error) => account.seeding_error = Some(error.code),
            }
            self.statistics_messages(&mut account, None).await;
            return Ok(account);
        }
        if self.config.kind == SiteKind::Hddolby {
            let value = self
                .statistics_get_json(self.hddolby_api_url("api/v1/user/data")?)
                .await?;
            if value["status"].as_i64() != Some(0) && value["status"].as_u64() != Some(0) {
                return Err(failure("site_statistics_response"));
            }
            let row = value["data"]
                .as_array()
                .and_then(|rows| rows.first())
                .ok_or_else(|| failure("site_statistics_response"))?;
            let mut account = parse::hddolby(row)?;
            match self.statistics_hddolby_seeding().await {
                Ok((samples, complete)) => {
                    parse::set_seeding(&mut account, samples, complete)?;
                    if !complete {
                        account.seeding_error = Some("site_statistics_incomplete".into());
                    }
                }
                Err(error) => account.seeding_error = Some(error.code),
            }
            // API key accounts expose unread counts only; message bodies need a browser cookie.
            self.statistics_messages(&mut account, None).await;
            return Ok(account);
        }
        if self.config.kind == SiteKind::Yema {
            // Yema uses `{ success, data }` rather than M-Team's `code`.
            let value = self
                .json_document(
                    self.read(
                        self.request(
                            Method::POST,
                            self.endpoint("openApi/user/fetchBasicInfo.json")?,
                            true,
                        )?
                        .header(reqwest::header::CONTENT_TYPE, "application/json")
                        .json(&json!({})),
                    )
                    .await?,
                )
                .await?;
            if value["success"].as_bool() != Some(true) {
                return Err(failure("site_statistics_response"));
            }
            let mut account = parse::yema(&value["data"])?;
            self.statistics_messages(&mut account, None).await;
            return Ok(account);
        }
        if self.config.kind == SiteKind::Rousi {
            let value = self
                .statistics_get_json(self.endpoint("api/v1/profile")?)
                .await?;
            if value["code"].as_i64() != Some(0) && value["code"].as_u64() != Some(0) {
                return Err(failure("site_statistics_response"));
            }
            let mut account = parse::rousi(&value["data"])?;
            self.statistics_messages(&mut account, None).await;
            return Ok(account);
        }
        if self.config.kind == SiteKind::Sunnypt {
            let value = self.statistics_get_json(self.endpoint("profile")?).await?;
            if value["code"].as_str() != Some("0")
                && value["code"].as_i64() != Some(0)
                && value["code"].as_u64() != Some(0)
            {
                return Err(failure("site_statistics_response"));
            }
            let mut account = parse::sunnypt(&value["data"])?;
            self.statistics_messages(&mut account, None).await;
            return Ok(account);
        }
        if self.config.kind == SiteKind::Tnode {
            let token = self
                .tnode_csrf()
                .await
                .map_err(|error| failure(&error.code))?;
            let response = self
                .read(
                    self.request(Method::GET, self.endpoint("api/user/getMainInfo")?, true)?
                        .header("X-CSRF-TOKEN", &token),
                )
                .await?;
            let value = self.json_document(response).await?;
            if value["status"].as_i64() != Some(200) && value["status"].as_u64() != Some(200) {
                return Err(failure("site_statistics_response"));
            }
            let mut account = parse::tnode(&value["data"])?;
            match self
                .statistics_tnode_seeding(&token, &account.user_id)
                .await
            {
                Ok((samples, complete)) => {
                    parse::set_seeding(&mut account, samples, complete)?;
                    if !complete {
                        account.seeding_error = Some("site_statistics_incomplete".into());
                    }
                }
                Err(error) => account.seeding_error = Some(error.code),
            }
            // TNode exposes unread counts only; message bodies are unsupported.
            self.statistics_messages(&mut account, None).await;
            return Ok(account);
        }
        let leech = self.config.kind == SiteKind::TorrentLeech;
        let zhixing = self.config.kind == SiteKind::NexusPhp
            && self.base.host_str() == Some("pt.zhixing.bjtu.edu.cn");
        let discuz = self.config.kind == SiteKind::NexusPhp
            && self
                .base
                .host_str()
                .is_some_and(|host| matches!(host, "skyeysnow.com" | "www.skyeysnow.com"));
        let home = self
            .statistics_html(self.endpoint(if leech || discuz || zhixing {
                ""
            } else {
                "index.php"
            })?)
            .await?;
        if zhixing {
            return self.zhixing_statistics(&home).await;
        }
        if discuz {
            return self.discuz_statistics(&home).await;
        }
        if crate::sites::statistics::nexus::rabbit(&self.config) {
            return self.rabbit_statistics(&home).await;
        }
        if self.config.kind == SiteKind::NexusPhp
            && self
                .base
                .host_str()
                .is_some_and(|host| matches!(host, "bitpt.cn" | "www.bitpt.cn"))
        {
            return self.bitpt_statistics(&home).await;
        }
        let (id, link) = match parse::profile_link(&home, leech) {
            Err(error) if error.code == "authentication" && !leech => {
                if let Ok(id) = parse::rabbit_user_id(&home) {
                    return self.small_horse_statistics(&home, id).await;
                }
                return Err(error);
            }
            result => result?,
        };
        // Validate a reported link before using its identity; never forward a cookie off-origin.
        let reported = self
            .base
            .join(&link)
            .map_err(|_| failure("site_statistics_identity"))?;
        if reported.origin() != self.base.origin() {
            return Err(failure("site_statistics_identity"));
        }
        let project_route = self.endpoint("p_user/user_detail.php")?;
        let project_profile = !leech && reported.path() == project_route.path();
        let mut profile = self.endpoint("userdetails.php")?;
        if leech {
            profile = self.endpoint("")?;
            profile
                .path_segments_mut()
                .map_err(|_| failure("site_statistics_identity"))?
                .pop_if_empty()
                .extend(["profile", &id, "view"]);
        } else if project_profile {
            profile = project_route;
            profile.query_pairs_mut().append_pair("uid", &id);
        } else {
            profile
                .query_pairs_mut()
                .append_pair(if link.contains("uuid=") { "uuid" } else { "id" }, &id);
        }
        let html = self.statistics_html(profile).await?;
        let template = crate::sites::statistics::nexus::template(&self.config);
        let mut account = parse::profile(&html, &home, &id, leech, template)?;
        if !leech {
            let project = project_profile
                || self
                    .base
                    .domain()
                    .is_some_and(|host| matches!(host, "star-space.net" | "www.star-space.net"));
            self.statistics_nexus(&mut account, &html, project).await;
            self.statistics_messages(&mut account, Some(&home)).await;
            return Ok(account);
        }
        match self.statistics_html_seeding(&id, leech).await {
            Ok((samples, complete)) => {
                parse::set_seeding(&mut account, samples, complete)?;
                if !complete {
                    account.seeding_error = Some("site_statistics_incomplete".into());
                }
            }
            Err(error) => account.seeding_error = Some(error.code),
        }
        self.statistics_messages(&mut account, Some(&home)).await;
        Ok(account)
    }

    async fn rabbit_request(&self, path: &str, parameters: Value) -> Result<Value> {
        let request = self
            .request(Method::POST, self.endpoint(path)?, true)?
            .header("Accept", "application/json, text/plain, */*")
            .header("X-Requested-With", "XMLHttpRequest")
            .json(&parameters);
        self.json_document(self.read(request).await?).await
    }

    async fn small_horse_statistics(&self, home: &str, id: u64) -> Result<SiteAccount> {
        let uid = id.to_string();
        let mut profile = self.endpoint("user.php")?;
        profile.query_pairs_mut().append_pair("id", &uid);
        let html = self.statistics_html(profile).await?;
        let mut account = parse::small_horse_profile(&html, home, id)?;
        let result = async {
            let mut page = 1;
            let mut samples = Vec::new();
            for _ in 0..10 {
                let mut url = self.endpoint("torrents.php")?;
                url.query_pairs_mut()
                    .extend_pairs([("type", "seeding"), ("userid", &uid)]);
                if page != 1 {
                    url.query_pairs_mut().append_pair("page", &page.to_string());
                }
                let (rows, next) = parse::small_horse_seeds(&self.statistics_html(url).await?)?;
                samples.extend(rows);
                if samples.len() > 2000 {
                    return Err(failure("site_limit"));
                }
                let Some(next) = next else {
                    return Ok((samples, true));
                };
                if next <= page {
                    return Err(failure("site_statistics_incomplete"));
                }
                page = next;
            }
            Ok((samples, false))
        }
        .await;
        match result {
            Ok((samples, complete)) => {
                parse::set_seeding(&mut account, samples, complete)?;
                if !complete {
                    account.seeding_error = Some("site_statistics_incomplete".into());
                }
            }
            Err(error) => account.seeding_error = Some(error.code),
        }
        Ok(account)
    }

    async fn bitpt_statistics(&self, home: &str) -> Result<SiteAccount> {
        let uid = parse::bitpt_user_id(home)?;
        let mut profile = self.endpoint("userdetails.php")?;
        profile.query_pairs_mut().append_pair("uid", &uid);
        let html = self.statistics_html(profile).await?;
        let mut account = parse::bitpt_profile(&html, &uid)?;
        let mut count = 0_u32;
        let mut bytes = 0_u64;
        let mut seen = HashSet::new();
        for page in 1..=10 {
            let mut url = self.endpoint("browse.php")?;
            url.query_pairs_mut().extend_pairs([
                ("t", "myseed"),
                ("st", "2"),
                ("d", "desc"),
                ("p", &page.to_string()),
            ]);
            let result = async { parse::bitpt_seeds(&self.statistics_html(url).await?) }.await;
            match result {
                Ok(rows) if rows.is_empty() => {
                    account.seeding = Some(count);
                    account.seeding_bytes = Some(bytes);
                    account.seeding_summary = true;
                    account.seeding_complete = true;
                    return Ok(account);
                }
                Ok(rows) => {
                    let digest = sha2::Sha256::digest(serde_json::to_vec(&rows)?);
                    if !seen.insert(digest) {
                        break;
                    }
                    for (_, value) in rows {
                        bytes = bytes
                            .checked_add(value)
                            .ok_or_else(|| failure("site_statistics_response"))?;
                        count += 1;
                    }
                }
                Err(error) => {
                    account.seeding_error = Some(error.code);
                    return Ok(account);
                }
            }
        }
        account.seeding_error = Some("site_statistics_incomplete".into());
        Ok(account)
    }

    async fn zhixing_statistics(&self, home: &str) -> Result<SiteAccount> {
        let id = parse::zhixing_identity(home)?;
        let profile = self.endpoint(&format!("user/{id}/"))?;
        let html = self.statistics_html(profile).await?;
        let mut account = parse::zhixing_profile(&html, id)?;
        let mut ids = HashSet::new();
        let mut bytes = 0_u64;
        for page in 1..=10 {
            let url = self.endpoint(&format!("user/{id}/seeding/p{page}"))?;
            let rows = match self
                .statistics_html(url)
                .await
                .and_then(|html| parse::zhixing_seeds(&html))
            {
                Ok(rows) => rows,
                Err(error) => {
                    account.seeding_error = Some(error.code);
                    return Ok(account);
                }
            };
            if rows.is_empty() {
                if !ids.is_empty() || !account.seeding_summary {
                    account.seeding = Some(ids.len() as u32);
                    account.seeding_bytes = Some(bytes);
                    account.seeding_summary = true;
                    account.seeding_complete = true;
                } else {
                    account.seeding_complete = account.seeding == Some(0);
                }
                return Ok(account);
            }
            for (id, size) in rows {
                if !ids.insert(id) {
                    account.seeding_error = Some("site_statistics_incomplete".into());
                    return Ok(account);
                }
                bytes = bytes
                    .checked_add(size)
                    .ok_or_else(|| failure("site_statistics_response"))?;
            }
        }
        account.seeding_error = Some("site_statistics_incomplete".into());
        Ok(account)
    }

    async fn discuz_statistics(&self, home: &str) -> Result<SiteAccount> {
        let (uid, username) = parse::discuz_identity(home)?;
        let mut profile = self.endpoint("home.php")?;
        profile.query_pairs_mut().extend_pairs([
            ("mod", "space"),
            ("uid", &uid),
            ("do", "profile"),
        ]);
        let mut account =
            parse::discuz_profile(&self.statistics_html(profile).await?, uid, username)?;
        let mut url = self.endpoint("forum.php")?;
        url.query_pairs_mut()
            .extend_pairs([("mod", "torrents"), ("cat_5up", "on")]);
        let result = async {
            let mut pages = HashSet::new();
            let mut samples = Vec::new();
            for _ in 0..10 {
                if !pages.insert(url.clone()) {
                    return Err(failure("site_statistics_incomplete"));
                }
                let html = self.statistics_html(url.clone()).await?;
                let (rows, next) = parse::discuz_seeds(&html)?;
                samples.extend(rows);
                if samples.len() > 2000 {
                    return Err(failure("site_limit"));
                }
                let Some(next) = next else {
                    return Ok((samples, true));
                };
                let next = url
                    .join(&next)
                    .map_err(|_| failure("site_statistics_identity"))?;
                let page = next
                    .query_pairs()
                    .find(|(key, _)| key == "page")
                    .and_then(|(_, value)| value.parse::<u32>().ok())
                    .filter(|page| *page > 1);
                if next.origin() != self.base.origin()
                    || next.path() != url.path()
                    || !next
                        .query_pairs()
                        .any(|(key, value)| key == "mod" && value == "torrents")
                {
                    return Err(failure("site_statistics_identity"));
                }
                let page = page
                    .ok_or_else(|| failure("site_statistics_identity"))?
                    .to_string();
                url.query_pairs_mut().clear().extend_pairs([
                    ("mod", "torrents"),
                    ("cat_5up", "on"),
                    ("page", &page),
                ]);
            }
            Ok((samples, false))
        }
        .await;
        match result {
            Ok((samples, complete)) => {
                parse::set_seeding(&mut account, samples, complete)?;
                if !complete {
                    account.seeding_error = Some("site_statistics_incomplete".into());
                }
            }
            Err(error) => account.seeding_error = Some(error.code),
        }
        Ok(account)
    }

    async fn rabbit_statistics(&self, home: &str) -> Result<SiteAccount> {
        let id = parse::rabbit_user_id(home)?;
        let mut profile = self.endpoint("user.php")?;
        profile.query_pairs_mut().append_pair("id", &id.to_string());
        let html = self.statistics_html(profile).await?;
        let mut account = parse::rabbit_profile(&html, home, id)?;
        let samples = async {
            let mut samples = Vec::new();
            for page in 1..=10 {
                let value = self
                    .rabbit_request(
                        "api/general",
                        json!({
                            "page": page, "limit": 200,
                            "action": "userTorrentsList", "data": {"type": "seeding", "id": id},
                        }),
                    )
                    .await?;
                let rows = value["data"]
                    .as_array()
                    .ok_or_else(|| failure("site_statistics_response"))?;
                if rows.len() > 200 {
                    return Err(failure("site_limit"));
                }
                for row in rows {
                    samples.push(SeedingSample {
                        bytes: row["size"]
                            .as_str()
                            .map(parse::size)
                            .transpose()?
                            .or(parse::number(&row["size"]).ok().flatten())
                            .ok_or_else(|| failure("site_statistics_response"))?,
                        seeders: parse::number(&row["seeders"])?
                            .unwrap_or(0)
                            .try_into()
                            .map_err(|_| failure("site_statistics_response"))?,
                    });
                }
                if rows.len() < 200 {
                    return Ok((samples, true));
                }
            }
            Ok((samples, false))
        }
        .await;
        match samples {
            Ok((rows, complete)) => {
                parse::set_seeding(&mut account, rows, complete)?;
                if !complete {
                    account.seeding_error = Some("site_statistics_incomplete".into());
                }
            }
            Err(error) => account.seeding_error = Some(error.code),
        }
        self.statistics_messages(&mut account, None).await;
        Ok(account)
    }
    async fn statistics_hddolby_seeding(&self) -> Result<(Vec<SeedingSample>, bool)> {
        let value = self
            .statistics_get_json(self.hddolby_api_url("api/v1/user/peers")?)
            .await?;
        if value["status"].as_i64() != Some(0) && value["status"].as_u64() != Some(0) {
            return Err(failure("site_statistics_response"));
        }
        let rows = value["data"]
            .as_array()
            .ok_or_else(|| failure("site_statistics_response"))?;
        if rows.len() > 2000 {
            return Err(failure("site_limit"));
        }
        let mut samples = Vec::with_capacity(rows.len());
        for row in rows {
            samples.push(SeedingSample {
                bytes: parse::number(&row["size"])?
                    .ok_or_else(|| failure("site_statistics_response"))?,
                seeders: parse::number(&row["seeders"])?
                    .map(u32::try_from)
                    .transpose()
                    .map_err(|_| failure("site_statistics_response"))?
                    .unwrap_or(1),
            });
        }
        Ok((samples, true))
    }
    async fn statistics_tnode_seeding(
        &self,
        token: &str,
        id: &str,
    ) -> Result<(Vec<SeedingSample>, bool)> {
        let mut url = self.endpoint("api/user/listTorrentActivity")?;
        url.query_pairs_mut()
            .append_pair("id", id)
            .append_pair("type", "seeding")
            .append_pair("page", "1")
            .append_pair("size", "20000");
        let response = self
            .read(
                self.request(Method::GET, url, true)?
                    .header("X-CSRF-TOKEN", token),
            )
            .await?;
        let value = self.json_document(response).await?;
        if value["status"].as_i64() != Some(200) && value["status"].as_u64() != Some(200) {
            return Err(failure("site_statistics_response"));
        }
        let rows = value["data"]["torrents"]
            .as_array()
            .ok_or_else(|| failure("site_statistics_response"))?;
        if rows.len() > 20000 {
            return Err(failure("site_limit"));
        }
        let mut samples = Vec::with_capacity(rows.len());
        for row in rows {
            samples.push(SeedingSample {
                bytes: parse::number(&row["size"])?
                    .ok_or_else(|| failure("site_statistics_response"))?,
                seeders: parse::number(&row["seeding"])?
                    .map(u32::try_from)
                    .transpose()
                    .map_err(|_| failure("site_statistics_response"))?
                    .unwrap_or(0),
            });
        }
        Ok((samples, true))
    }
    async fn statistics_mteam_seeding(
        &self,
        id: &str,
    ) -> Result<(Vec<SeedingSample>, bool, Option<u32>, Option<u32>)> {
        let status = self
            .statistics_json("api/tracker/myPeerStatus", json!({"uid":id}), true)
            .await?;
        let count = |v: &Value| {
            parse::number(v)?
                .map(u32::try_from)
                .transpose()
                .map_err(|_| failure("site_statistics_response"))
        };
        let seeders = count(&status["data"]["seeder"])?;
        let leechers = count(&status["data"]["leecher"])?;
        let mut samples = vec![];
        let mut seen = HashSet::new();
        for page in 1..=10 {
            let value = self
                .statistics_json(
                    "api/member/getUserTorrentList",
                    json!({"pageNumber":page,"pageSize":200,"type":"SEEDING","userid":id}),
                    false,
                )
                .await?;
            let rows = value["data"]["data"]
                .as_array()
                .ok_or_else(|| failure("site_statistics_response"))?;
            if rows.len() > 200 {
                return Err(failure("site_limit"));
            }
            for row in rows {
                let torrent = &row["torrent"];
                let id = torrent["id"]
                    .as_str()
                    .map(str::to_owned)
                    .or_else(|| torrent["id"].as_u64().map(|n| n.to_string()))
                    .ok_or_else(|| failure("site_statistics_response"))?;
                if !seen.insert(id) {
                    return Err(failure("site_statistics_response"));
                }
                samples.push(SeedingSample {
                    bytes: parse::number(&torrent["size"])?
                        .ok_or_else(|| failure("site_statistics_response"))?,
                    seeders: count(&torrent["source"])?
                        .ok_or_else(|| failure("site_statistics_response"))?,
                });
            }
            if rows.len() < 200 || seeders.is_some_and(|n| samples.len() >= n as usize) {
                let complete = seeders.is_none_or(|n| n as usize == samples.len());
                return Ok((samples, complete, seeders, leechers));
            }
        }
        Ok((samples, false, seeders, leechers))
    }
    async fn statistics_html_seeding(
        &self,
        id: &str,
        leech: bool,
    ) -> Result<(Vec<SeedingSample>, bool)> {
        let mut url = self.endpoint(if leech {
            ""
        } else {
            "getusertorrentlistajax.php"
        })?;
        if leech {
            url.path_segments_mut()
                .map_err(|_| failure("site_statistics_identity"))?
                .pop_if_empty()
                .extend(["profile", id, "seeding"]);
        } else {
            url.query_pairs_mut()
                .append_pair(
                    if uuid::Uuid::parse_str(id).is_ok() {
                        "useruuid"
                    } else {
                        "userid"
                    },
                    id,
                )
                .append_pair("type", "seeding");
        }
        let mut samples = vec![];
        let mut visited = HashSet::new();
        for _ in 0..10 {
            if !visited.insert(url.to_string()) {
                return Err(failure("site_statistics_response"));
            }
            let html = self.statistics_html(url.clone()).await?;
            let (page, next) =
                parse::seeding_html(&html, leech, crate::models::NexusAccountTemplate::Standard)?;
            samples.extend(page);
            if samples.len() > 2000 {
                return Err(failure("site_limit"));
            }
            let Some(next) = next else {
                return Ok((samples, true));
            };
            let mut next = url
                .join(&next)
                .map_err(|_| failure("site_statistics_response"))?;
            // Only the same seeding route and user may be paged; ignore arbitrary detail links.
            if next.origin() != self.base.origin() || next.path() != url.path() {
                return Err(failure("site_statistics_identity"));
            }
            if !leech {
                let key = if uuid::Uuid::parse_str(id).is_ok() {
                    "useruuid"
                } else {
                    "userid"
                };
                if next
                    .query_pairs()
                    .any(|(k, v)| matches!(k.as_ref(), "userid" | "useruuid") && v != id)
                {
                    return Err(failure("site_statistics_identity"));
                }
                if !next.query_pairs().any(|(k, _)| k == key) {
                    next.query_pairs_mut().append_pair(key, id);
                }
                if !next.query_pairs().any(|(k, _)| k == "type") {
                    next.query_pairs_mut().append_pair("type", "seeding");
                }
                if next
                    .query_pairs()
                    .any(|(k, v)| k == "type" && v != "seeding")
                {
                    return Err(failure("site_statistics_identity"));
                }
            }
            url = next;
        }
        Ok((samples, false))
    }
}
