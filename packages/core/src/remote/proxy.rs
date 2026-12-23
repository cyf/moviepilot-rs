use super::listener::BoundedListener;
use axum::{
    extract::{connect_info::Connected, ConnectInfo, Request, State},
    http::{header::HOST, HeaderMap, StatusCode},
    middleware::Next,
    response::{IntoResponse, Response},
    serve::IncomingStream,
};
use ipnet::IpNet;
use std::{
    net::{IpAddr, Ipv4Addr, Ipv6Addr},
    sync::Arc,
};

#[derive(Clone)]
pub(super) struct Peer(IpAddr);

impl Connected<IncomingStream<'_, BoundedListener>> for Peer {
    fn connect_info(stream: IncomingStream<'_, BoundedListener>) -> Self {
        Self(stream.remote_addr().ip().to_canonical())
    }
}

pub(super) async fn trusted_proxies() -> Arc<[IpNet]> {
    match std::env::var("trusted_proxies") {
        Ok(value) => parse_proxies(&value).unwrap_or_else(|| {
            tracing::warn!("Invalid trusted_proxies list. Ignoring X-Forwarded-For.");
            Arc::default()
        }),
        Err(std::env::VarError::NotPresent) if crate::in_docker_container() => {
            let mut networks = vec![
                IpNet::new_assert(Ipv4Addr::LOCALHOST.into(), 8).trunc(),
                IpNet::from(IpAddr::V6(Ipv6Addr::LOCALHOST)),
            ];
            for (path, ipv6) in [("/proc/net/route", false), ("/proc/net/ipv6_route", true)] {
                match tokio::fs::read_to_string(path).await {
                    Ok(routes) => networks.extend(gateway(&routes, ipv6).map(IpNet::from)),
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                    Err(error) => tracing::warn!(%path, %error, "Cannot determine Docker gateway"),
                }
            }
            networks.into()
        }
        Err(std::env::VarError::NotPresent) => Arc::default(),
        Err(std::env::VarError::NotUnicode(_)) => {
            tracing::warn!("Invalid trusted_proxies encoding. Ignoring X-Forwarded-For.");
            Arc::default()
        }
    }
}

fn parse_proxies(value: &str) -> Option<Arc<[IpNet]>> {
    if value.trim().is_empty() {
        return Some(Arc::default());
    }
    value
        .split(',')
        .map(|entry| {
            let addr = entry.trim();
            addr.parse::<IpNet>()
                .ok()
                .or_else(|| addr.parse::<IpAddr>().ok().map(IpNet::from))
        })
        .collect()
}

// Linux reports IPv4 routes in native byte order and IPv6 routes in network order.
// Trust only the next hop on the lowest-metric active default route.
fn gateway(routes: &str, ipv6: bool) -> Option<IpAddr> {
    routes.lines().filter_map(|line| {
        let fields: Vec<_> = line.split_whitespace().collect();
        let (metric, flags, address) = match (ipv6, fields.as_slice()) {
            (false, [_, "00000000", next, flags, _, _, metric, "00000000", ..]) => (
                metric.parse::<u32>().ok()?,
                *flags,
                IpAddr::V4(Ipv4Addr::from(u32::from_str_radix(next, 16).ok()?.to_ne_bytes())),
            ),
            (true, ["00000000000000000000000000000000", "00", _, "00", next, metric, _, _, flags, _]) => (
                u32::from_str_radix(metric, 16).ok()?,
                *flags,
                IpAddr::V6(Ipv6Addr::from(u128::from_str_radix(next, 16).ok()?)),
            ),
            _ => return None,
        };
        let flags = u32::from_str_radix(flags, 16).ok()?;
        const UP: u32 = 0x1;
        const GATEWAY: u32 = 0x2;
        const REJECT: u32 = 0x200;
        (flags & (UP | GATEWAY | REJECT) == (UP | GATEWAY) && !address.is_unspecified()).then_some((metric, address))
    }).min_by_key(|(metric, _)| *metric).map(|(_, address)| address)
}

fn client_ip(peer: IpAddr, headers: &HeaderMap, trusted: &[IpNet]) -> IpAddr {
    let mut current = peer;
    // Each trusted proxy vouches only for the hop immediately to its left.
    for header in headers.get_all("x-forwarded-for").iter().rev() {
        let Ok(value) = header.to_str() else {
            return peer;
        };
        for hop in value.rsplit(',') {
            if !trusted.iter().any(|net| net.contains(&current)) {
                return current;
            }
            let Ok(ip) = hop.trim().parse::<IpAddr>() else {
                return peer;
            };
            current = ip.to_canonical();
        }
    }
    current
}

pub(super) async fn identify(
    State(trusted): State<Arc<[IpNet]>>,
    ConnectInfo(Peer(peer)): ConnectInfo<Peer>,
    mut request: Request,
    next: Next,
) -> Response {
    // Reject ambiguous messages without restricting the external domain or port.
    let mut hosts = request.headers().get_all(HOST).iter();
    if let Some(host) = hosts.next() {
        if hosts.next().is_some()
            || request.uri().authority().is_some_and(|authority| {
                !host
                    .as_bytes()
                    .eq_ignore_ascii_case(authority.as_str().as_bytes())
            })
        {
            return StatusCode::BAD_REQUEST.into_response();
        }
    }
    let client_ip = client_ip(peer, request.headers(), &trusted);
    request.headers_mut().remove("x-forwarded-for");
    request.extensions_mut().insert(client_ip);
    let response = next.run(request).await;
    tracing::debug!(%client_ip, status = response.status().as_u16(), "HTTP request completed");
    response
}

#[cfg(test)]
#[path = "../../tests/unit/proxy.rs"]
mod tests;
