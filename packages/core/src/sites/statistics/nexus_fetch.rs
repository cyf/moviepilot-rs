//! Account-bound routes for NexusPHP variants, including validated AJAX/CSRF links.
use super::super::DirectSite;
use crate::{
    models::NexusAccountTemplate,
    sites::statistics::{
        failure,
        nexus::{self, Route, Totals},
        parse, SeedingSample, SiteAccount,
    },
    Result,
};
use std::collections::HashSet;

struct Details {
    samples: Vec<SeedingSample>,
    totals: Totals,
    exhausted: bool,
    summary_only: bool,
}
impl DirectSite {
    pub(super) async fn statistics_nexus(
        &self,
        account: &mut SiteAccount,
        profile: &str,
        project: bool,
    ) {
        // A profile's explicit aggregates survive optional list failures. Samples
        // from its embedded panel are never promoted to unproven total counts.
        let totals = match nexus::enrich_profile(account, profile) {
            Ok(totals) => totals,
            Err(error) => {
                account.seeding_error = Some(error.code);
                return;
            }
        };
        match nexus::profile_samples(profile) {
            Ok(samples) => account.distribution = samples,
            Err(error) => account.seeding_error = Some(error.code),
        }
        let mut details = Details {
            samples: vec![],
            totals,
            exhausted: false,
            summary_only: false,
        };
        let result = self
            .statistics_nexus_details(&account.user_id, profile, project, &mut details)
            .await;
        details.totals.apply(account);
        let bytes = details
            .samples
            .iter()
            .try_fold(0u64, |sum, sample| sum.checked_add(sample.bytes));
        let Some(bytes) = bytes else {
            account.seeding_error = Some("site_statistics_response".into());
            return;
        };
        let matched = details
            .totals
            .count
            .is_none_or(|count| count as usize == details.samples.len())
            && details.totals.bytes.is_none_or(|total| total == bytes);
        let complete = result.is_ok()
            && details.exhausted
            && !details.summary_only
            && !details.totals.changed
            && matched;
        if !details.samples.is_empty() || complete {
            account.distribution = details.samples;
        }
        if complete {
            account.seeding = Some(account.distribution.len() as u32);
            account.seeding_bytes = Some(bytes);
        }
        account.seeding_complete = complete;
        account.seeding_error = if let Err(error) = result {
            Some(error.code)
        } else if !complete && !details.summary_only {
            Some("site_statistics_incomplete".into())
        } else {
            None
        };
    }
    fn nexus_account_url(
        &self,
        mut url: url::Url,
        id: &str,
        csrf: Option<&str>,
    ) -> Result<url::Url> {
        if url.origin() != self.base.origin()
            || !url.username().is_empty()
            || url.password().is_some()
            || url.fragment().is_some()
        {
            return Err(failure("site_statistics_identity"));
        }
        let route = [
            "getusertorrentlistajax.php",
            "getusertorrentlist.php",
            "ajax_getusertorrentlist.php",
            "torrents.php",
            "viewtorrentsdetail.php",
            "viewusertorrents.php",
            "snatchlist.php",
        ]
        .into_iter()
        .find(|route| {
            self.endpoint(route)
                .is_ok_and(|known| known.path() == url.path())
        })
        .ok_or_else(|| failure("site_statistics_identity"))?;
        let id_route = matches!(
            route,
            "viewtorrentsdetail.php" | "viewusertorrents.php" | "snatchlist.php"
        );
        let owner_key = if id_route {
            "id"
        } else if nexus::template(&self.config) == NexusAccountTemplate::Standard
            && uuid::Uuid::parse_str(id).is_ok()
        {
            "useruuid"
        } else {
            "userid"
        };
        let owner = url
            .query_pairs()
            .filter(|(key, _)| {
                matches!(key.as_ref(), "userid" | "useruuid") || id_route && key == "id"
            })
            .map(|(key, value)| (key.into_owned(), value.into_owned()))
            .collect::<Vec<_>>();
        if owner.len() > 1
            || owner
                .first()
                .is_some_and(|(key, value)| key != owner_key || value != id)
        {
            return Err(failure("site_statistics_identity"));
        }
        if owner.is_empty() {
            url.query_pairs_mut().append_pair(owner_key, id);
        }
        let types = url
            .query_pairs()
            .filter(|(key, _)| key == "type")
            .map(|(_, value)| value.into_owned())
            .collect::<Vec<_>>();
        if types.len() > 1 || types.first().is_some_and(|value| value != "seeding") {
            return Err(failure("site_statistics_identity"));
        }
        if route == "snatchlist.php" {
            let actions = url
                .query_pairs()
                .filter(|(key, _)| key == "action")
                .map(|(_, value)| value.into_owned())
                .collect::<Vec<_>>();
            match actions.as_slice() {
                [] => {
                    url.query_pairs_mut().append_pair("action", "torrents");
                }
                [action] if action == "torrents" => {}
                _ => return Err(failure("site_statistics_identity")),
            }
        }
        if route == "viewusertorrents.php" {
            let mut states = url.query_pairs().filter(|(key, _)| key == "show");
            match states.next() {
                Some((_, value)) if value == "seeding" && states.next().is_none() => {}
                None => {
                    drop(states);
                    url.query_pairs_mut().append_pair("show", "seeding");
                }
                _ => return Err(failure("site_statistics_identity")),
            }
        } else if route != "viewtorrentsdetail.php" {
            if route == "torrents.php"
                && nexus::template(&self.config) == NexusAccountTemplate::Keepfrds
            {
                let options = url
                    .query_pairs()
                    .filter(|(key, _)| key == "option-torrents")
                    .map(|(_, value)| value.into_owned())
                    .collect::<Vec<_>>();
                if options.len() > 1 || options.first().is_some_and(|value| value != "3") {
                    return Err(failure("site_statistics_identity"));
                }
                if options.is_empty() {
                    url.query_pairs_mut().append_pair("option-torrents", "3");
                }
            } else if types.is_empty() {
                url.query_pairs_mut().append_pair("type", "seeding");
            }
        }
        let tokens = url
            .query_pairs()
            .filter(|(key, _)| key == "csrf")
            .map(|(_, value)| value.into_owned())
            .collect::<Vec<_>>();
        if tokens.len() > 1
            || tokens
                .first()
                .is_some_and(|value| csrf.is_none_or(|expected| expected != value))
        {
            return Err(failure("site_statistics_identity"));
        }
        if let Some(csrf) = csrf {
            if tokens.is_empty() {
                url.query_pairs_mut().append_pair("csrf", csrf);
            }
        }
        Ok(url)
    }
    async fn statistics_nexus_details(
        &self,
        id: &str,
        profile: &str,
        project: bool,
        details: &mut Details,
    ) -> Result<()> {
        let template = nexus::template(&self.config);
        let route = match template {
            NexusAccountTemplate::Standard if project => "viewusertorrents.php",
            NexusAccountTemplate::Pterclub => "getusertorrentlist.php",
            NexusAccountTemplate::Keepfrds => "torrents.php",
            NexusAccountTemplate::Sjtu => "viewtorrentsdetail.php",
            NexusAccountTemplate::FileList => "snatchlist.php",
            _ => "getusertorrentlistajax.php",
        };
        let mut url = self.endpoint(route)?;
        let mut csrf = None;
        // SJTU has an account summary endpoint, never a general torrent listing.
        if !matches!(
            template,
            NexusAccountTemplate::Sjtu | NexusAccountTemplate::FileList
        ) && route != "viewusertorrents.php"
        {
            match nexus::profile_route(profile, id)? {
                Some(Route::Link(link)) => {
                    url = self
                        .endpoint("userdetails.php")?
                        .join(&link)
                        .map_err(|_| failure("site_statistics_identity"))?
                }
                Some(Route::Csrf(token)) => {
                    csrf = Some(token);
                    url = self.endpoint("ajax_getusertorrentlist.php")?;
                }
                None => {}
            }
        }
        url = self.nexus_account_url(url, id, csrf.as_deref())?;
        let mut visited = HashSet::new();
        for page in 0..10 {
            if !visited.insert(url.to_string()) {
                return Err(failure("site_statistics_response"));
            }
            let html = self.statistics_html(url.clone()).await?;
            let summary = nexus::summary(&html)?;
            if template == NexusAccountTemplate::Sjtu {
                if summary.count.is_none() {
                    return Err(failure("site_statistics_response"));
                }
                details.totals.merge(summary);
                details.exhausted = true;
                details.summary_only = true;
                return Ok(());
            }
            details.totals.merge(summary);
            if page == 0 {
                if let Some(link) = nexus::expanded_route(&html)? {
                    let next = self.nexus_account_url(
                        url.join(&link)
                            .map_err(|_| failure("site_statistics_identity"))?,
                        id,
                        csrf.as_deref(),
                    )?;
                    if next.path() != url.path() {
                        url = next;
                        continue;
                    }
                }
            }
            let (batch, next) = parse::seeding_html(&html, false, template)?;
            if details.samples.len() + batch.len() > 2000 {
                return Err(failure("site_limit"));
            }
            details.samples.extend(batch);
            let Some(next) = next else {
                details.exhausted = true;
                return Ok(());
            };
            let next = self.nexus_account_url(
                url.join(&next)
                    .map_err(|_| failure("site_statistics_identity"))?,
                id,
                csrf.as_deref(),
            )?;
            if next.path() != url.path() {
                return Err(failure("site_statistics_identity"));
            }
            url = next;
        }
        Ok(())
    }
}
