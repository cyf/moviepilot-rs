use moviepilot_core::{
    models::{
        PluginContributions, PluginFilesystemPermission, PluginManifest, PluginMenuEntry,
        PluginPermissions,
    },
    plugins, AppError,
};
use serde_json::json;

fn manifest() -> PluginManifest {
    PluginManifest {
        id: "catalogue".into(),
        name: "Catalogue plugin".into(),
        version: "1.0.0".into(),
        sdk_version: 1,
        executable: "plugin".into(),
        ..Default::default()
    }
}

fn code(error: AppError) -> String {
    error.code
}

#[test]
fn legacy_manifests_default_new_catalogue_fields() {
    let value = json!({
        "id": "legacy",
        "name": "Legacy plugin",
        "version": "1.0.0",
        "sdk_version": 1,
        "executable": "plugin"
    });
    let parsed: PluginManifest = serde_json::from_value(value).unwrap();
    assert_eq!(parsed.contributions, PluginContributions::default());
    assert!(parsed.menu.is_empty());
    assert!(parsed.permissions.is_none());
    plugins::validate(&parsed).unwrap();
}

#[test]
fn app_center_metadata_and_permission_profiles_validate() {
    let mut parsed = manifest();
    parsed.contributions = PluginContributions {
        page: true,
        sidebar_nav: true,
        ..Default::default()
    };
    parsed.menu.push(PluginMenuEntry {
        id: "home".into(),
        title: "Catalogue".into(),
        description: "Browse the installed catalogue".into(),
        icon: "icons/catalogue.svg".into(),
        path: "pages/home".into(),
        section: "workspace".into(),
        order: 10,
        permission: Some("read_only_public".into()),
    });
    parsed.permissions = Some(PluginPermissions {
        operations: vec!["read_only_public".into(), "system_config_get".into()],
        network: true,
        filesystem: PluginFilesystemPermission::DataDir,
    });
    plugins::validate(&parsed).unwrap();
    let policy = plugins::PluginPolicy::from_manifest(&parsed);
    assert!(policy.allows("dashboard"));
    assert!(policy.allows("system_config_get"));

    let round_trip: PluginManifest =
        serde_json::from_value(serde_json::to_value(parsed).unwrap()).unwrap();
    assert_eq!(round_trip.menu[0].path, "pages/home");
    assert_eq!(
        round_trip.permissions.unwrap().filesystem,
        PluginFilesystemPermission::DataDir
    );
}

#[test]
fn permission_declarations_reject_unknown_duplicate_and_protected_operations() {
    for operations in [
        vec!["not_an_operation"],
        vec!["dashboard", "dashboard"],
        vec!["get_settings"],
    ] {
        let mut parsed = manifest();
        parsed.permissions = Some(PluginPermissions {
            operations: operations.into_iter().map(str::to_owned).collect(),
            ..Default::default()
        });
        assert_eq!(
            code(plugins::validate(&parsed).unwrap_err()),
            "plugin_permission"
        );
    }
}

#[test]
fn plugin_storage_operations_are_valid_permissions() {
    let mut parsed = manifest();
    parsed.permissions = Some(PluginPermissions {
        operations: vec![
            "plugin_data_get".into(),
            "plugin_data_save".into(),
            "plugin_data_del".into(),
        ],
        ..Default::default()
    });
    plugins::validate(&parsed).unwrap();
}

#[test]
fn menu_metadata_rejects_duplicates_and_unsafe_paths() {
    let mut duplicate = manifest();
    duplicate.menu = vec![
        PluginMenuEntry {
            id: "home".into(),
            title: "Home".into(),
            path: "pages/home".into(),
            ..Default::default()
        },
        PluginMenuEntry {
            id: "home".into(),
            title: "Other".into(),
            path: "pages/other".into(),
            ..Default::default()
        },
    ];
    assert_eq!(
        code(plugins::validate(&duplicate).unwrap_err()),
        "plugin_menu"
    );

    for path in ["/absolute", "../outside", "pages\\home", "C:drive"] {
        let mut parsed = manifest();
        parsed.menu.push(PluginMenuEntry {
            id: "home".into(),
            title: "Home".into(),
            path: path.into(),
            ..Default::default()
        });
        assert_eq!(code(plugins::validate(&parsed).unwrap_err()), "plugin_menu");
    }
}

#[test]
fn permission_filesystem_unknown_value_is_rejected_during_deserialization() {
    let value = json!({
        "id": "filesystem",
        "name": "Filesystem plugin",
        "version": "1.0.0",
        "sdk_version": 1,
        "executable": "plugin",
        "permissions": { "filesystem": "home_directory" }
    });
    assert!(serde_json::from_value::<PluginManifest>(value).is_err());
}
