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

#[test]
fn randomized_envelopes_reject_wrong_keys_and_corruption() {
    let key = Zeroizing::new(random_bytes::<32>().unwrap());
    let wrong = Zeroizing::new(random_bytes::<32>().unwrap());
    let value = uuid::Uuid::new_v4().to_string();
    let data = Credentials::from([("tmdb_token".into(), value.clone())]);
    let first = seal_vault(&data, &key, None).unwrap();
    let second = seal_vault(&data, &key, Some(&first.nonce)).unwrap();
    assert_ne!(first.nonce, second.nonce);
    assert_ne!(first.salt, second.salt);
    assert!(decode_fixed::<12>(&first.nonce).is_ok());
    assert!(decode_fixed::<16>(&first.tag).is_ok());
    let bytes = serde_json::to_vec(&first).unwrap();
    assert!(!String::from_utf8_lossy(&bytes).contains(&value));
    assert!(open_vault(&bytes, &key).unwrap().1 == data);
    assert_eq!(
        open_vault(&bytes, &wrong).err().unwrap().code,
        "vault_key_mismatch"
    );
    for field in ["salt", "encapsulation", "nonce", "ciphertext", "tag"] {
        let mut envelope: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        let mut field_bytes = STANDARD.decode(envelope[field].as_str().unwrap()).unwrap();
        field_bytes[0] ^= 1;
        envelope[field] = serde_json::Value::String(STANDARD.encode(field_bytes));
        assert!(open_vault(&serde_json::to_vec(&envelope).unwrap(), &key).is_err());
    }
}
