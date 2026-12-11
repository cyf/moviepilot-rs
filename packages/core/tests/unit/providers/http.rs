use super::{parse_rss_proxy, rss_client};
use std::time::Duration;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
};

#[tokio::test]
async fn socks5h_routes_the_rss_request_and_resolves_the_origin_at_the_proxy() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let proxy = parse_rss_proxy(&format!("socks5h://{}", listener.local_addr().unwrap())).unwrap();
    let server = tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        let mut greeting = [0; 3];
        stream.read_exact(&mut greeting).await.unwrap();
        assert_eq!(greeting, [5, 1, 0]);
        stream.write_all(&[5, 0]).await.unwrap();
        let mut connect = [0; 5];
        stream.read_exact(&mut connect).await.unwrap();
        assert_eq!(&connect[..4], &[5, 1, 0, 3]);
        let mut address = vec![0; connect[4] as usize + 2];
        stream.read_exact(&mut address).await.unwrap();
        assert_eq!(&address[..address.len() - 2], b"feed.invalid");
        assert_eq!(&address[address.len() - 2..], &80u16.to_be_bytes());
        stream
            .write_all(&[5, 0, 0, 1, 127, 0, 0, 1, 0, 80])
            .await
            .unwrap();
        let mut request = Vec::new();
        while !request.ends_with(b"\r\n\r\n") {
            assert!(request.len() < 4096);
            request.push(stream.read_u8().await.unwrap());
        }
        assert!(request.starts_with(b"GET /rss HTTP/1.1\r\n"));
        stream
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 3\r\nConnection: close\r\n\r\nRSS")
            .await
            .unwrap();
    });
    let client = rss_client(false, Some(Duration::from_secs(3)), Some(proxy)).unwrap();
    assert_eq!(
        client
            .get("http://feed.invalid/rss")
            .send()
            .await
            .unwrap()
            .text()
            .await
            .unwrap(),
        "RSS"
    );
    server.await.unwrap();
}
