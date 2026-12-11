use super::*;
use tokio::io::AsyncReadExt;

#[tokio::test]
async fn idle_connection_deadline_releases_its_connection_permit() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let _client = TcpStream::connect(listener.local_addr().unwrap())
        .await
        .unwrap();
    let (stream, _) = listener.accept().await.unwrap();
    let gate = Arc::new(Semaphore::new(1));
    let mut connection = Connection {
        stream,
        _permit: gate.clone().acquire_owned().await.unwrap(),
        deadline: Box::pin(tokio::time::sleep(Duration::from_millis(10))),
    };
    let error = tokio::time::timeout(Duration::from_secs(1), connection.read_u8())
        .await
        .unwrap()
        .unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::TimedOut);
    assert_eq!(gate.available_permits(), 0);
    drop(connection);
    assert_eq!(gate.available_permits(), 1);
}
