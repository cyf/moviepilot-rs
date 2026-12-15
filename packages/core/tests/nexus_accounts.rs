use moviepilot_core::{
    models::*, providers::SiteProvider, sites::statistics::*, sites::DirectSite, vault::Vault,
    AppError, Engine, Result,
};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::Duration,
};
use tempfile::tempdir;
use wiremock::{
    matchers::{header, method, path, query_param},
    Mock, MockServer, ResponseTemplate,
};

const COOKIE: &str = "uid=42; secret=PRIVATE_ACCOUNT_COOKIE";
#[derive(Default)]
struct MemoryVault(Mutex<HashMap<String, String>>);
impl Vault for MemoryVault {
    fn get(&self, key: &str) -> Result<String> {
        self.0
            .lock()
            .unwrap()
            .get(key)
            .cloned()
            .ok_or_else(|| AppError::new("credentials", "Missing fixture secret"))
    }
    fn set(&self, key: &str, value: &str) -> Result<()> {
        self.0.lock().unwrap().insert(key.into(), value.into());
        Ok(())
    }
}
fn config(server: &MockServer, template: NexusAccountTemplate) -> SiteConfig {
    SiteConfig {
        name: "Nexus mirror".into(),
        url: format!("{}/prefix", server.uri()),
        account_template: template,
        ..Default::default()
    }
}
fn profile(extra: &str) -> String {
    format!(
        r#"<html><a href="userdetails.php?id=42">账户 影迷</a><table><tr><td>上传量</td><td>8 TiB</td></tr><tr><td>下载量</td><td>2 TiB</td></tr></table>{extra}</html>"#
    )
}
async fn pages(server: &MockServer, extra: &str) {
    Mock::given(method("GET"))
        .and(path("/prefix/index.php"))
        .and(header("cookie", COOKIE))
        .respond_with(ResponseTemplate::new(200).set_body_string(
            r#"<div id="info_block"><a href="userdetails.php?id=42">Me</a></div>"#,
        ))
        .mount(server)
        .await;
    Mock::given(method("GET"))
        .and(path("/prefix/userdetails.php"))
        .and(query_param("id", "42"))
        .and(header("cookie", COOKIE))
        .respond_with(ResponseTemplate::new(200).set_body_string(profile(extra)))
        .mount(server)
        .await;
}
fn rows(template: NexusAccountTemplate, count: u32, next: &str) -> String {
    let entries = (0..count).map(|i|match template {
        NexusAccountTemplate::Pterclub => format!(r#"<tr><td>电影</td><td><a href="details.php?id={i}&amp;passkey=PRIVATE_ACCOUNT_URL">Film {i}</a></td><td>昨天</td><td>1 GiB</td><td><a>{}</a></td></tr>"#,i+1),
        NexusAccountTemplate::Keepfrds => format!(r#"<tr><td>电影</td><td><a href="details.php?id={i}">Film {i}</a></td><td>123</td><td>1月7天</td><td>7.29GiB</td><td>4</td></tr>"#),
        _ => format!(r#"<tr><td><a href="details.php?id={i}">Film {i}</a></td><td>电影</td><td>1 GiB</td><td>3</td></tr>"#),
    }).collect::<String>();
    format!("<div id='outer'><table class='torrents'>{entries}</table>{next}</div>")
}
fn embedded() -> &'static str {
    "<table><tr><td>当前做种</td><td><table><tbody><tr><td>详情</td><td><a>Profile film</a></td><td>电影</td><td>10 GiB</td><td>12</td></tr></tbody></table></td></tr></table>"
}
async fn account(server: &MockServer, template: NexusAccountTemplate) -> SiteAccount {
    DirectSite::new(config(server, template), Some(COOKIE.into()))
        .unwrap()
        .account_statistics()
        .await
        .unwrap()
}
async fn wait(engine: &Engine, id: &str) -> Job {
    tokio::time::timeout(Duration::from_secs(8), async {
        loop {
            let job = engine.db.get::<Job>("jobs", id).unwrap().unwrap();
            if job.state != "running" {
                return job;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap()
}

#[tokio::test]
async fn pterclub_navigation_headers_unmarked_pages_and_explicit_aggregates_are_preserved() {
    let server = MockServer::start().await;
    pages(
        &server,
        &format!(
            "{}<table><tr><td>做种大小</td><td>5.522 TB</td></tr></table>",
            embedded()
        ),
    )
    .await;
    Mock::given(path("/prefix/getusertorrentlist.php"))
        .and(query_param("userid", "42"))
        .and(query_param("type", "seeding"))
        .respond_with(|request: &wiremock::Request| {
            assert_eq!(
                request.headers["accept-language"],
                "zh-CN,zh;q=0.9,en;q=0.8"
            );
            assert_eq!(request.headers["sec-fetch-dest"], "document");
            assert_eq!(request.headers["sec-fetch-mode"], "navigate");
            assert_eq!(request.headers["sec-fetch-site"], "same-origin");
            assert!(request.headers["accept"]
                .to_str()
                .unwrap()
                .starts_with("text/html"));
            let next = if request.url.query_pairs().any(|(k, _)| k == "page") {
                ""
            } else {
                "<a rel='next' href='getusertorrentlist.php?page=2'>下一页</a>"
            };
            ResponseTemplate::new(200).set_body_string(format!(
                "<h1>正在做种的种子（共 470 个）</h1>{}",
                rows(NexusAccountTemplate::Pterclub, 1, next)
            ))
        })
        .expect(2)
        .mount(&server)
        .await;
    let result = account(&server, NexusAccountTemplate::Pterclub).await;
    assert_eq!(result.seeding, Some(470));
    assert_eq!(
        result.seeding_bytes,
        Some((5.522 * 1024f64.powi(4)).round() as u64)
    );
    assert_eq!(result.distribution.len(), 2);
    assert!(!result.seeding_complete);
    assert!(result.seeding_summary);
    assert_eq!(
        result.seeding_error.as_deref(),
        Some("site_statistics_incomplete")
    );
    for request in server.received_requests().await.unwrap() {
        assert_eq!(request.headers["cookie"], COOKIE);
        assert_eq!(request.headers["sec-fetch-mode"], "navigate");
    }
    let serialized = serde_json::to_string(&result).unwrap();
    for secret in ["PRIVATE_ACCOUNT", "passkey", "details.php", "<table"] {
        assert!(!serialized.contains(secret));
    }
}

#[tokio::test]
async fn complete_list_replaces_profile_samples_and_parses_coin_level_and_leeching_fields() {
    let server = MockServer::start().await;
    pages(&server,&format!(r#"{}<table><tr><td>等级</td><td><img title="贵宾 VIP" src="private-level.png"></td></tr><tr><td>注册日期</td><td>2020-01-02</td></tr></table><div>Torrents leeching: 2</div><span class="ucoin-symbol ucoin-gold">1</span><span class="ucoin-symbol ucoin-silver">2</span><span class="ucoin-symbol ucoin-copper">3</span>"#,embedded())).await;
    Mock::given(path("/prefix/getusertorrentlist.php"))
        .respond_with(ResponseTemplate::new(200).set_body_string(rows(
            NexusAccountTemplate::Pterclub,
            2,
            "",
        )))
        .mount(&server)
        .await;
    let result = account(&server, NexusAccountTemplate::Pterclub).await;
    assert_eq!(result.level.as_deref(), Some("贵宾 VIP"));
    assert_eq!(result.joined_at.as_deref(), Some("2020-01-02"));
    assert_eq!(result.bonus, Some(10203.));
    assert_eq!(result.leeching, Some(2));
    assert_eq!(result.seeding, Some(2));
    assert_eq!(result.seeding_bytes, Some(2 * 1024u64.pow(3)));
    assert_eq!(result.distribution.len(), 2);
    assert_eq!(result.distribution[0].seeders, 1);
    assert!(result.seeding_complete);
    assert!(!result.seeding_summary);
    assert!(result.seeding_error.is_none());
}

#[tokio::test]
async fn keepfrds_duration_column_is_not_a_size_and_partial_samples_do_not_become_totals() {
    let server = MockServer::start().await;
    pages(
        &server,
        "<table><tr><td>当前做种</td><td><a>7</a></td></tr></table>",
    )
    .await;
    Mock::given(path("/prefix/torrents.php"))
        .and(query_param("option-torrents", "3"))
        .and(query_param("userid", "42"))
        .respond_with(|request: &wiremock::Request| {
            assert!(!request.headers.contains_key("sec-fetch-mode"));
            ResponseTemplate::new(200).set_body_string(rows(NexusAccountTemplate::Keepfrds, 1, ""))
        })
        .expect(1)
        .mount(&server)
        .await;
    let result = account(&server, NexusAccountTemplate::Keepfrds).await;
    assert_eq!(result.seeding, Some(7));
    assert!(result.seeding_bytes.is_none());
    assert!(result.seeding_summary);
    assert_eq!(
        result.distribution[0].bytes,
        (7.29 * 1024f64.powi(3)).round() as u64
    );
    assert_eq!(result.distribution[0].seeders, 4);
    assert!(!result.seeding_complete);
}

#[tokio::test]
async fn sjtu_summary_only_never_follows_a_global_torrent_listing_or_invents_size() {
    let server = MockServer::start().await;
    for count in [0, 21] {
        server.reset().await;
        pages(
            &server,
            "<a href='torrents.php?type=seeding'>All torrents</a>",
        )
        .await;
        Mock::given(path("/prefix/viewtorrentsdetail.php")).and(query_param("id","42")).respond_with(ResponseTemplate::new(200).set_body_string(format!("<div>当前做种 {count} 完成种子数 2 未完成种子数 138</div><a rel='next' href='torrents.php?type=seeding'>Next</a>"))).expect(1).mount(&server).await;
        let result = account(&server, NexusAccountTemplate::Sjtu).await;
        assert_eq!(result.seeding, Some(count));
        assert!(result.seeding_bytes.is_none());
        assert!(result.distribution.is_empty());
        assert!(result.seeding_summary);
        assert!(!result.seeding_complete);
        assert!(result.seeding_error.is_none());
        assert_eq!(server.received_requests().await.unwrap().len(), 3);
    }
}

#[tokio::test]
async fn missing_summary_and_failed_lists_keep_explicit_profile_totals_and_fallback_samples() {
    let server = MockServer::start().await;
    for template in [NexusAccountTemplate::Pterclub, NexusAccountTemplate::Sjtu] {
        server.reset().await;
        pages(
            &server,
            &format!("{}<div>当前做种: 7 做种大小: 5 TiB</div>", embedded()),
        )
        .await;
        let route = if template == NexusAccountTemplate::Pterclub {
            "/prefix/getusertorrentlist.php"
        } else {
            "/prefix/viewtorrentsdetail.php"
        };
        let response = if template == NexusAccountTemplate::Pterclub {
            ResponseTemplate::new(403)
        } else {
            ResponseTemplate::new(200)
                .set_body_string("<table><tr><td>Unrecognized summary</td></tr></table>")
        };
        Mock::given(path(route))
            .respond_with(response)
            .mount(&server)
            .await;
        let result = account(&server, template).await;
        assert_eq!(result.seeding, Some(7));
        assert_eq!(result.seeding_bytes, Some(5 * 1024u64.pow(4)));
        assert_eq!(result.distribution.len(), 1);
        assert_eq!(result.distribution[0].bytes, 10 * 1024u64.pow(3));
        assert!(result.seeding_summary);
        assert!(result.seeding_error.is_some());
        assert!(!result.seeding_complete);
    }
}

#[tokio::test]
async fn explicit_zero_summary_fields_and_zero_ucoin_do_not_become_unknown() {
    let server = MockServer::start().await;
    pages(
        &server,
        "<div>当前做种: 0 做种大小: 0 B</div><span class='ucoin-symbol ucoin-gold'>0</span>",
    )
    .await;
    Mock::given(path("/prefix/getusertorrentlist.php"))
        .respond_with(
            ResponseTemplate::new(200).set_body_string("<div>当前做种: 0 做种大小: 0 B</div>"),
        )
        .mount(&server)
        .await;
    let result = account(&server, NexusAccountTemplate::Pterclub).await;
    assert_eq!(result.seeding, Some(0));
    assert_eq!(result.seeding_bytes, Some(0));
    assert_eq!(result.bonus, Some(0.));
    assert!(result.seeding_complete);
    assert!(result.seeding_summary);
}

#[tokio::test]
async fn csrf_account_reads_keep_tokens_in_memory_and_restore_the_same_token_on_next_pages() {
    let server = MockServer::start().await;
    let root = tempdir().unwrap();
    let engine = Engine::with_vault(root.path(), Arc::new(MemoryVault::default())).unwrap();
    let site = engine
        .save_site(
            config(&server, NexusAccountTemplate::Standard),
            Some(COOKIE),
        )
        .unwrap();
    pages(&server,r#"<meta name="x-csrf" content="PRIVATE_CSRF_中文 &amp; ?"><a href="javascript: getusertorrentlistajax('42', 'seeding')">List</a>"#).await;
    Mock::given(path("/prefix/ajax_getusertorrentlist.php"))
        .and(query_param("userid", "42"))
        .and(query_param("type", "seeding"))
        .and(query_param("csrf", "PRIVATE_CSRF_中文 & ?"))
        .respond_with(|request: &wiremock::Request| {
            let next = if request.url.query_pairs().any(|(k, _)| k == "page") {
                ""
            } else {
                "<a rel='next' href='?page=2'>Next</a>"
            };
            ResponseTemplate::new(200).set_body_string(rows(
                NexusAccountTemplate::Standard,
                1,
                next,
            ))
        })
        .expect(2)
        .mount(&server)
        .await;
    let job = engine
        .start_site_statistics(vec![site.config.id.clone()])
        .unwrap();
    assert_eq!(wait(&engine, &job.id).await.state, "completed");
    let result = engine
        .site_statistics(Some(&site.config.id))
        .unwrap()
        .remove(0);
    assert_eq!(result.latest.unwrap().account.seeding, Some(2));
    for collection in ["site_statistics", "site_account_history", "jobs"] {
        let saved = serde_json::to_string(&engine.db.list::<Value>(collection).unwrap()).unwrap();
        for secret in [
            "PRIVATE_CSRF",
            "PRIVATE_ACCOUNT",
            "javascript:",
            "ajax_getusertorrentlist",
        ] {
            assert!(!saved.contains(secret));
        }
    }
}

#[tokio::test]
async fn invalid_profile_routes_do_not_receive_cookies_or_trigger_unbounded_requests() {
    let server = MockServer::start().await;
    let foreign = MockServer::start().await;
    let links = [
        format!(
            "{}/getusertorrentlist.php?userid=42&type=seeding",
            foreign.uri()
        ),
        "getusertorrentlist.php?userid=99&type=seeding".into(),
        "getusertorrentlist.php?userid=42&userid=42&type=seeding".into(),
        "getusertorrentlist.php?userid=42&type=leeching&seeding=1".into(),
        "/outside/getusertorrentlist.php?userid=42&type=seeding".into(),
        "getusertorrentlist.php?userid=42&type=seeding#fragment".into(),
    ];
    for link in links {
        server.reset().await;
        pages(
            &server,
            &format!(
                "<div>当前做种 7</div><a href='{}'>List</a>",
                link.replace('&', "&amp;")
            ),
        )
        .await;
        let result = account(&server, NexusAccountTemplate::Standard).await;
        assert_eq!(
            result.seeding_error.as_deref(),
            Some("site_statistics_identity")
        );
        assert_eq!(result.seeding, Some(7));
        assert_eq!(server.received_requests().await.unwrap().len(), 2);
    }
    assert!(foreign.received_requests().await.unwrap().is_empty());
}

#[tokio::test]
async fn profile_javascript_is_never_executed_and_wrong_account_parameters_are_rejected() {
    let server = MockServer::start().await;
    pages(&server,r#"<meta name="x-csrf" content="PRIVATE_CSRF"><a href="javascript: getusertorrentlistajax('99', 'seeding')">List</a><script>fetch('https://never.example/credentials')</script>"#).await;
    let result = account(&server, NexusAccountTemplate::Standard).await;
    assert_eq!(
        result.seeding_error.as_deref(),
        Some("site_statistics_identity")
    );
    assert_eq!(server.received_requests().await.unwrap().len(), 2);
}

#[tokio::test]
async fn csrf_pagination_rejects_token_replacement_account_changes_and_route_changes() {
    let server = MockServer::start().await;
    for link in [
        "?page=2&csrf=OTHER_TOKEN",
        "?page=2&userid=99",
        "torrents.php?userid=42&type=seeding",
    ] {
        server.reset().await;
        pages(&server,r#"<meta name="x-csrf" content="PRIVATE_CSRF"><a href="javascript: getusertorrentlistajax('42', 'seeding')">List</a>"#).await;
        Mock::given(path("/prefix/ajax_getusertorrentlist.php"))
            .respond_with(ResponseTemplate::new(200).set_body_string(rows(
                NexusAccountTemplate::Standard,
                1,
                &format!(
                    "<a rel='nofollow next' href='{}'>»</a>",
                    link.replace('&', "&amp;")
                ),
            )))
            .mount(&server)
            .await;
        let result = account(&server, NexusAccountTemplate::Standard).await;
        assert_eq!(
            result.seeding_error.as_deref(),
            Some("site_statistics_identity")
        );
        assert_eq!(server.received_requests().await.unwrap().len(), 3);
    }
}

#[tokio::test]
async fn explicit_full_list_expansion_is_account_bound_and_does_not_add_preview_rows_twice() {
    let server = MockServer::start().await;
    pages(&server, embedded()).await;
    Mock::given(path("/prefix/getusertorrentlistajax.php"))
        .respond_with(ResponseTemplate::new(200).set_body_string(rows(
            NexusAccountTemplate::Standard,
            1,
            "<a href='torrents.php?type=seeding'>Full list</a>",
        )))
        .mount(&server)
        .await;
    Mock::given(path("/prefix/torrents.php"))
        .and(query_param("userid", "42"))
        .and(query_param("type", "seeding"))
        .respond_with(ResponseTemplate::new(200).set_body_string(rows(
            NexusAccountTemplate::Standard,
            2,
            "",
        )))
        .expect(1)
        .mount(&server)
        .await;
    let result = account(&server, NexusAccountTemplate::Standard).await;
    assert_eq!(result.seeding, Some(2));
    assert_eq!(result.distribution.len(), 2);
    assert_eq!(result.seeding_bytes, Some(2 * 1024u64.pow(3)));
    assert!(result.seeding_complete);
}

#[tokio::test]
async fn changing_reported_totals_across_pages_marks_even_matching_samples_incomplete() {
    let server = MockServer::start().await;
    pages(&server, "<div>当前做种 3</div>").await;
    Mock::given(path("/prefix/getusertorrentlist.php"))
        .respond_with(|request: &wiremock::Request| {
            let next = if request.url.query_pairs().any(|(k, _)| k == "page") {
                ""
            } else {
                "<a rel='next' href='?page=2'>Next</a>"
            };
            ResponseTemplate::new(200).set_body_string(format!(
                "<div>当前做种 2 做种大小 2 GiB</div>{}",
                rows(NexusAccountTemplate::Pterclub, 1, next)
            ))
        })
        .mount(&server)
        .await;
    let result = account(&server, NexusAccountTemplate::Pterclub).await;
    assert_eq!(result.seeding, Some(2));
    assert_eq!(result.seeding_bytes, Some(2 * 1024u64.pow(3)));
    assert_eq!(result.distribution.len(), 2);
    assert!(!result.seeding_complete);
    assert_eq!(
        result.seeding_error.as_deref(),
        Some("site_statistics_incomplete")
    );
}

#[tokio::test]
async fn oversized_lists_and_endless_pagination_remain_bounded_and_keep_summary_fields() {
    let server = MockServer::start().await;
    for oversized in [true, false] {
        server.reset().await;
        pages(&server, "<div>当前做种 3000 做种大小 5 TiB</div>").await;
        Mock::given(path("/prefix/getusertorrentlist.php"))
            .respond_with(move |request: &wiremock::Request| {
                let page = request
                    .url
                    .query_pairs()
                    .find(|(k, _)| k == "page")
                    .map(|(_, v)| v.parse::<u32>().unwrap())
                    .unwrap_or(0);
                assert!(page < 10);
                ResponseTemplate::new(200).set_body_string(rows(
                    NexusAccountTemplate::Pterclub,
                    if oversized { 2001 } else { 1 },
                    &format!("<a rel='next' href='?page={}'>Next</a>", page + 1),
                ))
            })
            .mount(&server)
            .await;
        let result = account(&server, NexusAccountTemplate::Pterclub).await;
        assert_eq!(result.seeding, Some(3000));
        assert_eq!(result.seeding_bytes, Some(5 * 1024u64.pow(4)));
        assert!(!result.seeding_complete);
        assert_eq!(
            result.seeding_error.as_deref(),
            Some(if oversized {
                "site_limit"
            } else {
                "site_statistics_incomplete"
            })
        );
        assert_eq!(
            server.received_requests().await.unwrap().len(),
            if oversized { 3 } else { 12 }
        );
    }
}

#[tokio::test]
async fn template_changes_preserve_credentials_and_prevent_publication_from_old_layout_jobs() {
    let server = MockServer::start().await;
    let root = tempdir().unwrap();
    let vault = Arc::new(MemoryVault::default());
    let engine = Engine::with_vault(root.path(), vault.clone()).unwrap();
    let mut site = engine
        .save_site(
            config(&server, NexusAccountTemplate::Standard),
            Some(COOKIE),
        )
        .unwrap();
    pages(&server, "").await;
    Mock::given(path("/prefix/getusertorrentlistajax.php"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_string(rows(NexusAccountTemplate::Standard, 1, ""))
                .set_delay(Duration::from_millis(200)),
        )
        .mount(&server)
        .await;
    let job = engine
        .start_site_statistics(vec![site.config.id.clone()])
        .unwrap();
    site.config.account_template = NexusAccountTemplate::Keepfrds;
    site = engine.save_site(site.config, None).unwrap();
    assert_eq!(wait(&engine, &job.id).await.state, "failed");
    assert!(engine.site_statistics(Some(&site.config.id)).unwrap()[0]
        .latest
        .is_none());
    assert!(engine.sites().unwrap()[0].credential_saved);
    Mock::given(path("/prefix/torrents.php"))
        .and(header("cookie", COOKIE))
        .respond_with(ResponseTemplate::new(200).set_body_string(rows(
            NexusAccountTemplate::Keepfrds,
            1,
            "",
        )))
        .mount(&server)
        .await;
    let job = engine
        .start_site_statistics(vec![site.config.id.clone()])
        .unwrap();
    assert_eq!(wait(&engine, &job.id).await.state, "completed");
    assert_eq!(
        engine.site_statistics(Some(&site.config.id)).unwrap()[0]
            .latest
            .as_ref()
            .unwrap()
            .account
            .distribution[0]
            .seeders,
        4
    );
    drop(engine);
    let engine = Engine::with_vault(root.path(), vault).unwrap();
    assert_eq!(
        engine.sites().unwrap()[0].config.account_template,
        NexusAccountTemplate::Keepfrds
    );
    assert!(engine.sites().unwrap()[0].credential_saved);
}

#[test]
fn legacy_configs_and_snapshots_default_new_fields_without_a_database_migration() {
    let config: SiteConfig =
        serde_json::from_value(json!({"name":"Legacy","url":"https://tracker.example"})).unwrap();
    assert_eq!(config.account_template, NexusAccountTemplate::Auto);
    let mut value = serde_json::to_value(SiteAccount::default()).unwrap();
    value.as_object_mut().unwrap().remove("seeding_summary");
    assert!(
        !serde_json::from_value::<SiteAccount>(value)
            .unwrap()
            .seeding_summary
    );
    assert!(serde_json::from_value::<SiteConfig>(json!({"account_template":"unknown"})).is_err());
}

#[tokio::test]
async fn later_page_failure_preserves_already_read_summary_and_marks_collected_samples_partial() {
    let server = MockServer::start().await;
    pages(&server, embedded()).await;
    Mock::given(path("/prefix/getusertorrentlist.php"))
        .respond_with(|request: &wiremock::Request| {
            if request.url.query_pairs().any(|(key, _)| key == "page") {
                ResponseTemplate::new(403)
            } else {
                ResponseTemplate::new(200).set_body_string(format!(
                    "<div>当前做种 470 做种大小 5 TiB</div>{}",
                    rows(
                        NexusAccountTemplate::Pterclub,
                        2,
                        "<a rel='next' href='?page=2'>Next</a>"
                    )
                ))
            }
        })
        .mount(&server)
        .await;
    let result = account(&server, NexusAccountTemplate::Pterclub).await;
    assert_eq!(result.seeding, Some(470));
    assert_eq!(result.seeding_bytes, Some(5 * 1024u64.pow(4)));
    assert_eq!(result.distribution.len(), 2);
    assert_eq!(result.distribution[0].seeders, 1);
    assert!(!result.seeding_complete);
    assert_eq!(result.seeding_error.as_deref(), Some("authentication"));
}

#[tokio::test]
async fn multilingual_pagination_and_rel_tokens_follow_only_the_next_account_page() {
    let server = MockServer::start().await;
    for (rel, label) in [
        ("", "下一页 &gt;&gt;"),
        ("", "下一頁 »"),
        ("", "next &gt;"),
        ("", "NEXT"),
        ("", "»"),
        ("nofollow next", "Page two"),
        ("NEXT nofollow", "More"),
    ] {
        server.reset().await;
        pages(&server, "").await;
        let next = format!(
            "<a href='details.php?id=42'>Next film</a><a rel='{rel}' href='?page=2'>{label}</a>"
        );
        Mock::given(path("/prefix/getusertorrentlistajax.php"))
            .and(query_param("userid", "42"))
            .and(query_param("type", "seeding"))
            .respond_with(move |request: &wiremock::Request| {
                let page = request.url.query_pairs().any(|(key, _)| key == "page");
                ResponseTemplate::new(200).set_body_string(rows(
                    NexusAccountTemplate::Standard,
                    1,
                    if page { "" } else { &next },
                ))
            })
            .expect(2)
            .mount(&server)
            .await;
        let result = account(&server, NexusAccountTemplate::Standard).await;
        assert!(
            result.seeding_complete,
            "{rel} {label}: incomplete seeding statistics"
        );
        assert_eq!(result.seeding, Some(2));
        assert_eq!(result.distribution.len(), 2);
        assert_eq!(server.received_requests().await.unwrap().len(), 4);
    }
}
