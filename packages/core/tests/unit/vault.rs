use super::*;

#[test]
fn callback_tokens_require_a_revision_in_their_own_namespace() {
    let revision = uuid::Uuid::new_v4();
    assert!(validate(&format!("media_server_callback_token:{revision}")).is_ok());
    for key in [
        "media_server_callback_token",
        "media_server_callback_token:",
        "media_server_callback_token:invalid",
        &format!("media_server_callback_token:{revision}:extra"),
        &format!("media_server_callback:{revision}"),
    ] {
        assert_eq!(validate(key).unwrap_err().code, "validation", "{key}");
    }
}

#[test]
fn system_vault_accepts_revisioned_mcp_keys_without_broadening_other_namespaces() {
    let revision = uuid::Uuid::new_v4();
    let provider = uuid::Uuid::new_v4();
    assert!(validate("remote_client_token").is_ok());
    assert!(validate(&format!("model_credential:{provider}:{revision}")).is_ok());
    assert!(validate(&format!("server_credential:{provider}:{revision}")).is_ok());
    assert!(validate(&format!("server_credential:{provider}:invalid")).is_err());
    assert!(validate(&format!("server_credential:{provider}:{revision}:extra")).is_err());
    assert!(validate(&format!("downloader_credential:{provider}:{revision}")).is_ok());
    assert!(validate(&format!("downloader_credential:{provider}:invalid")).is_err());
    assert!(validate(&format!(
        "downloader_credential:{provider}:{revision}:extra"
    ))
    .is_err());
    assert!(validate(&format!("mcp_client_credential:{provider}:{revision}")).is_ok());
    assert!(validate(&format!("mcp_token:{revision}")).is_ok());
    assert!(validate(&format!("webhook_credential:{provider}:{revision}")).is_ok());
    assert!(SECRET_KEYS.iter().all(|key| validate(key).is_ok()));
    for key in [
        "mcp_token",
        "mcp_token:",
        "mcp_token:invalid",
        "model_credential:invalid",
        "mcp_client_credential:invalid",
        "webhook_credential:invalid",
        &format!("webhook_credential:{provider}:invalid"),
        &format!("webhook_credential:{provider}:{revision}:extra"),
        &format!("mcp_client_credential:{provider}:{revision}:extra"),
        &format!("model_credential:{provider}:invalid"),
        &format!("model_credential:{provider}:{revision}:extra"),
        &format!("mcp_token:{revision}:extra"),
        &format!("unknown:{revision}"),
    ] {
        assert_eq!(validate(key).unwrap_err().code, "validation", "{key}");
    }
}
