use crate::models::SiteKind;
use serde_json::{json, Map, Value};

pub(super) struct Tracker {
    pub name: &'static str,
    pub domain: &'static str,
    pub adapter: SiteKind,
}

// Known tracker domains.
pub(super) const TRACKERS: &[Tracker] = &[
    Tracker {
        name: "M-Team",
        domain: "m-team.cc",
        adapter: SiteKind::Mtorrent,
    },
    Tracker {
        name: "M-Team",
        domain: "m-team.io",
        adapter: SiteKind::Mtorrent,
    },
    Tracker {
        name: "Milkie",
        domain: "milkie.cc",
        adapter: SiteKind::Milkie,
    },
    Tracker {
        name: "YemaPT",
        domain: "yemapt.org",
        adapter: SiteKind::Yema,
    },
    Tracker {
        name: "ZhuQue",
        domain: "zhuque.in",
        adapter: SiteKind::Tnode,
    },
    Tracker {
        name: "HDDolby",
        domain: "hddolby.com",
        adapter: SiteKind::Hddolby,
    },
    Tracker {
        name: "Rousi",
        domain: "rousi.pro",
        adapter: SiteKind::Rousi,
    },
    Tracker {
        name: "SunnyPT",
        domain: "sunnypt.top",
        adapter: SiteKind::Sunnypt,
    },
    Tracker {
        name: "MonikaDesign",
        domain: "monikadesign.uk",
        adapter: SiteKind::Unit3d,
    },
    Tracker {
        name: "Audiences",
        domain: "audiences.me",
        adapter: SiteKind::NexusPhp,
    },
    Tracker {
        name: "HhanClub",
        domain: "hhanclub.net",
        adapter: SiteKind::NexusPhp,
    },
    Tracker {
        name: "HDChina",
        domain: "hdchina.org",
        adapter: SiteKind::NexusPhp,
    },
    Tracker {
        name: "HDHome",
        domain: "hdhome.org",
        adapter: SiteKind::NexusPhp,
    },
    Tracker {
        name: "PTHome",
        domain: "pthome.net",
        adapter: SiteKind::NexusPhp,
    },
    Tracker {
        name: "PTerClub",
        domain: "pterclub.com",
        adapter: SiteKind::NexusPhp,
    },
    Tracker {
        name: "PTerClub",
        domain: "pterclub.net",
        adapter: SiteKind::NexusPhp,
    },
    Tracker {
        name: "KeepFRDS",
        domain: "keepfrds.com",
        adapter: SiteKind::NexusPhp,
    },
    Tracker {
        name: "ToTheGlory",
        domain: "totheglory.im",
        adapter: SiteKind::NexusPhp,
    },
    Tracker {
        name: "TLF",
        domain: "pt.eastgame.org",
        adapter: SiteKind::NexusPhp,
    },
    Tracker {
        name: "TorrentLeech",
        domain: "torrentleech.org",
        adapter: SiteKind::TorrentLeech,
    },
    Tracker {
        name: "IPTorrents",
        domain: "iptorrents.com",
        adapter: SiteKind::Iptorrents,
    },
];

pub(crate) fn entries() -> Map<String, Value> {
    TRACKERS
        .iter()
        .map(|tracker| {
            (
                tracker.domain.into(),
                json!({
                    "name": tracker.name, "url": format!("https://{}/", tracker.domain),
                    "adapter": tracker.adapter,
                }),
            )
        })
        .collect()
}

pub(crate) fn lookup(url: &str) -> Option<(&'static str, SiteKind)> {
    let url = url::Url::parse(url).ok()?;
    let host = url.host_str()?;
    TRACKERS
        .iter()
        .find(|tracker| {
            host == tracker.domain
                || host
                    .strip_suffix(tracker.domain)
                    .is_some_and(|prefix| prefix.ends_with('.'))
        })
        .map(|tracker| (tracker.name, tracker.adapter))
}
