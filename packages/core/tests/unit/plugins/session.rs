use super::*;
use crate::models::PluginPermissions;

#[test]
fn system_configuration_requires_an_explicit_manifest_grant() {
    let default_manifest = PluginManifest {
        permissions: Some(PluginPermissions {
            operations: Vec::new(),
            network: false,
            ..Default::default()
        }),
        ..Default::default()
    };
    let default_policy = PluginPolicy::from_manifest(&default_manifest);
    assert!(!default_policy.allows("system_config_get"));

    let granted_manifest = PluginManifest {
        permissions: Some(PluginPermissions {
            operations: SYSTEM_CONFIG_OPERATIONS
                .iter()
                .map(|value| (*value).into())
                .collect(),
            network: false,
            ..Default::default()
        }),
        ..Default::default()
    };
    let granted_policy = PluginPolicy::from_manifest(&granted_manifest);
    for operation in SYSTEM_CONFIG_OPERATIONS {
        assert!(granted_policy.allows(operation));
    }
}

#[test]
fn unknown_or_protected_operations_are_not_granted_by_a_manifest() {
    let manifest = PluginManifest {
        permissions: Some(PluginPermissions {
            operations: vec![
                "not_an_operation".into(),
                "get_settings".into(),
                "save_media_server_callbacks".into(),
                "rotate_media_server_callback_token".into(),
                "system_config_get".into(),
            ],
            network: false,
            ..Default::default()
        }),
        ..Default::default()
    };
    let policy = PluginPolicy::from_manifest(&manifest);
    assert!(!policy.allows("not_an_operation"));
    assert!(!policy.allows("get_settings"));
    assert!(!policy.allows("save_media_server_callbacks"));
    assert!(!policy.allows("rotate_media_server_callback_token"));
    assert!(policy.allows("system_config_get"));
}
