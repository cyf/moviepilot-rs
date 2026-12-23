use super::*;
use axum::{middleware::from_fn_with_state, routing::get, Extension, Router};
use tokio::net::TcpListener;

#[test]
fn only_the_default_gateways_are_trusted() {
    let ipv4 = "eth0 00000000 010011AC 0003 0 0 20 00000000
                eth1 00000000 010012AC 0003 0 0 10 00000000
                eth2 00000000 010013AC 0002 0 0 0 00000000
                eth3 00000000 010014AC 0203 0 0 0 00000000
                eth4 000012AC 010015AC 0003 0 0 0 0000FFFF";
    assert_eq!(gateway(ipv4, false), Some(IpAddr::from([172, 18, 0, 1])));
    let ipv6 = "00000000000000000000000000000000 00 00000000000000000000000000000000 00 fe800000000000000000000000000001 00000400 00000000 00000000 00000003 eth0";
    assert_eq!(gateway(ipv6, true), Some("fe80::1".parse().unwrap()));
    assert_eq!(gateway("Iface Destination Gateway Flags", false), None);
    assert_eq!(gateway("", true), None);
}

#[test]
fn forwarded_addresses_stop_at_the_first_untrusted_hop() {
    let trusted = parse_proxies("127.0.0.0/8, ::1/128, 172.18.0.1, 2001:db8:1::/64").unwrap();
    let mut headers = HeaderMap::new();
    headers.append(
        "x-forwarded-for",
        "203.0.113.99, 198.51.100.7".parse().unwrap(),
    );
    headers.append(
        "x-forwarded-for",
        "2001:db8:1::a, ::ffff:127.0.0.2".parse().unwrap(),
    );
    for peer in ["127.0.0.3", "::1", "172.18.0.1"] {
        let peer = peer.parse().unwrap();
        assert_eq!(
            client_ip(peer, &headers, &trusted).to_string(),
            "198.51.100.7"
        );
        assert_eq!(client_ip(peer, &headers, &[]), peer);
    }
    let neighbor = "172.18.0.2".parse().unwrap();
    assert_eq!(client_ip(neighbor, &headers, &trusted), neighbor);
}

#[test]
fn invalid_proxy_settings_or_forwarded_addresses_do_not_grant_trust() {
    assert!(parse_proxies("").unwrap().is_empty());
    assert!(parse_proxies("127.0.0.1,not-an-ip").is_none());
    assert!(parse_proxies("10.0.0.0/33").is_none());
    let trusted = parse_proxies("127.0.0.1").unwrap();
    let peer = "127.0.0.1".parse().unwrap();
    let mut headers = HeaderMap::new();
    assert_eq!(client_ip(peer, &headers, &trusted), peer);
    for value in ["unknown", "192.0.2.1,", "192.0.2.1, invalid, 127.0.0.1"] {
        headers.insert("x-forwarded-for", value.parse().unwrap());
        assert_eq!(client_ip(peer, &headers, &trusted), peer);
    }
}

#[tokio::test]
async fn tunnel_hosts_and_forwarded_clients_are_independent_of_the_listener_port() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/", listener.local_addr().unwrap());
    let router = Router::new()
        .route(
            "/",
            get(
                |Extension(ip): Extension<IpAddr>, headers: HeaderMap| async move {
                    assert!(!headers.contains_key("x-forwarded-for"));
                    ip.to_string()
                },
            ),
        )
        .layer(from_fn_with_state(
            parse_proxies("127.0.0.0/8").unwrap(),
            identify,
        ))
        .into_make_service_with_connect_info::<Peer>();
    let server = tokio::spawn(async move {
        axum::serve(BoundedListener::new(listener), router)
            .await
            .unwrap();
    });
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    for host in ["media.example.com", "media.example.com:8443"] {
        let response = client
            .get(&url)
            .header("host", host)
            .header("x-forwarded-for", "192.0.2.1, 198.51.100.2")
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap();
        assert_eq!(response.text().await.unwrap(), "198.51.100.2");
    }
    server.abort();
}
