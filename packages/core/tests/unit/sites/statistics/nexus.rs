use super::*;
#[test]
fn automatic_templates_match_exact_known_hosts_and_explicit_mirrors_override() {
    for (host, expected) in [
        ("pterclub.net", NexusAccountTemplate::Pterclub),
        ("www.pterclub.com", NexusAccountTemplate::Pterclub),
        ("keepfrds.com", NexusAccountTemplate::Keepfrds),
        ("pt.sjtu.edu.cn", NexusAccountTemplate::Sjtu),
        ("pterclub.net.example.com", NexusAccountTemplate::Standard),
        ("sub.keepfrds.com", NexusAccountTemplate::Standard),
    ] {
        let mut config = SiteConfig {
            url: format!("https://{host}/prefix"),
            ..Default::default()
        };
        assert_eq!(template(&config), expected);
        config.account_template = NexusAccountTemplate::Sjtu;
        assert_eq!(template(&config), NexusAccountTemplate::Sjtu);
        config.kind = SiteKind::TorrentLeech;
        assert_eq!(template(&config), NexusAccountTemplate::Standard);
    }
}
