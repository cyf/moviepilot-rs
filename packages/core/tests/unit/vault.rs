use super::*;

#[test]
fn managed_vault_generates_a_private_key_and_reuses_it_after_restart() {
    let root = tempfile::tempdir().unwrap();
    let vault = ProfileVault::new(root.path());
    vault.ensure_initialized_with(None).unwrap();
    let path = root.path().join(MANAGED_KEY);
    let original = fs::read(&path).unwrap();
    assert_eq!(original.len(), 32);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }
    #[cfg(windows)]
    assert_managed_key_permissions(&path);
    let encrypted = fs::read(vault.data_path()).unwrap();
    assert!(open_vault(&encrypted, &vault.read_key_file(&path).unwrap())
        .unwrap()
        .1
        .is_empty());
    let restarted = ProfileVault::new(root.path());
    restarted.ensure_initialized_with(None).unwrap();
    assert!(fs::read(&path).unwrap() == original);
    assert!(fs::read(restarted.data_path()).unwrap() == encrypted);
}

#[cfg(windows)]
fn assert_managed_key_permissions(path: &Path) {
    use std::{os::windows::ffi::OsStrExt, ptr};
    use windows_sys::Win32::{
        Foundation::LocalFree,
        Security::{
            Authorization::{
                ConvertSecurityDescriptorToStringSecurityDescriptorW, GetNamedSecurityInfoW,
                SDDL_REVISION_1, SE_FILE_OBJECT,
            },
            DACL_SECURITY_INFORMATION,
        },
    };
    let path: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    let mut descriptor = ptr::null_mut();
    assert_eq!(
        unsafe {
            GetNamedSecurityInfoW(
                path.as_ptr(),
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION,
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null_mut(),
                &mut descriptor,
            )
        },
        0
    );
    let mut sddl = ptr::null_mut();
    let mut length = 0;
    let result = unsafe {
        ConvertSecurityDescriptorToStringSecurityDescriptorW(
            descriptor,
            SDDL_REVISION_1,
            DACL_SECURITY_INFORMATION,
            &mut sddl,
            &mut length,
        )
    };
    unsafe { LocalFree(descriptor) };
    assert_ne!(result, 0);
    let acl =
        String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(sddl, length as usize) });
    unsafe { LocalFree(sddl.cast()) };
    assert!(acl.starts_with("D:P"), "ACL must be protected: {acl}");
    assert_eq!(acl.matches('(').count(), 3, "Unexpected ACL: {acl}");
    for trustee in ["OW", "SY", "BA"] {
        assert!(
            acl.contains(&format!(";{trustee})")),
            "Unexpected ACL: {acl}"
        );
    }
}

#[test]
fn managed_vault_rejects_missing_invalid_and_wrong_keys_without_replacement() {
    let root = tempfile::tempdir().unwrap();
    let vault = ProfileVault::new(root.path());
    vault.ensure_initialized_with(None).unwrap();
    let path = root.path().join(MANAGED_KEY);
    let encrypted = fs::read(vault.data_path()).unwrap();
    fs::remove_file(&path).unwrap();
    assert_eq!(
        vault.ensure_initialized_with(None).unwrap_err().code,
        "vault_key"
    );
    assert!(!path.exists());

    let wrong = Zeroizing::new(random_bytes::<32>().unwrap());
    write_master_key(&path, &wrong).unwrap();
    assert_eq!(
        vault.ensure_initialized_with(None).unwrap_err().code,
        "vault_key_mismatch"
    );
    assert!(fs::read(&path).unwrap() == wrong[..]);

    fs::write(&path, b"invalid").unwrap();
    assert_eq!(
        vault.ensure_initialized_with(None).unwrap_err().code,
        "vault_key"
    );
    assert!(fs::read(&path).unwrap() == b"invalid");
    assert!(fs::read(vault.data_path()).unwrap() == encrypted);
}

#[test]
fn managed_vault_resumes_after_key_creation_and_supports_external_keys() {
    let root = tempfile::tempdir().unwrap();
    let key = Zeroizing::new(random_bytes::<32>().unwrap());
    let path = root.path().join(MANAGED_KEY);
    write_master_key(&path, &key).unwrap();
    let vault = ProfileVault::new(root.path());
    vault.ensure_initialized_with(None).unwrap();
    assert!(fs::read(&path).unwrap() == key[..]);

    let external_root = tempfile::tempdir().unwrap();
    let external = ProfileVault::new(external_root.path());
    external.ensure_initialized_with(Some(key)).unwrap();
    assert!(!external_root.path().join(MANAGED_KEY).exists());
    assert!(external.data_path().is_file());
}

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
