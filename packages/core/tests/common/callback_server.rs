use moviepilot_core::{accounts::Accounts, Engine};
use std::{net::TcpListener, sync::Arc};

pub async fn start(engine: &Arc<Engine>) {
    let password = uuid::Uuid::new_v4().simple().to_string();
    Accounts::new(&engine.db)
        .initialize("fixture-owner", &password)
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
