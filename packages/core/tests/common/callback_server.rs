use moviepilot_core::{accounts::Accounts, Engine};
use std::{net::TcpListener, sync::Arc};

pub async fn start(engine: &Arc<Engine>) {
    Accounts::new(&engine.db)
        .initialize("fixture-owner", "fixture-only long passphrase")
        .unwrap();
    let mut server = engine.mcp_state().unwrap().config;
    server.enabled = true;
    server.port = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    assert!(engine.save_mcp_config(server).await.unwrap().running);
}
