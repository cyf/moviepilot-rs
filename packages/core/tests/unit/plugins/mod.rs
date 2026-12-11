use super::{
    desktop_resource_names, python_requirement, resolve_python_shim, validate_python_version,
    PythonShimLocations,
};
use std::{
    fs,
    path::{Path, PathBuf},
};

fn install_shim(path: &Path) {
    fs::create_dir_all(path.join("bridge")).unwrap();
    fs::write(
        path.join("bridge/host.py"),
        "# installed compatibility host\n",
    )
    .unwrap();
}

#[test]
fn python_bridge_development_lookup_resolves_the_real_sibling_package() {
    let development = Path::new(env!("CARGO_MANIFEST_DIR")).join("../compat");
    let resolved = resolve_python_shim(PythonShimLocations {
        development: Some(&development),
        ..Default::default()
    })
    .unwrap();
    assert_eq!(
        fs::canonicalize(resolved).unwrap(),
        fs::canonicalize(development).unwrap()
    );
}

#[test]
fn python_bridge_linux_resource_name_matches_the_actual_tauri_configuration() {
    let config: serde_json::Value = serde_json::from_str(include_str!(
        "../../../../../apps/desktop/native/tauri.conf.json"
    ))
    .unwrap();
    assert_eq!(
        config["productName"].as_str(),
        Some(desktop_resource_names()[0])
    );
    assert_eq!(
        config["bundle"]["resources"]["../../../packages/compat/"],
        "compat/"
    );
}

#[test]
fn python_bridge_finds_installed_windows_and_macos_layouts_before_development() {
    for (executable, relative) in [
        ("app/mpd.exe", "app/compat"),
        ("app/mpd.exe", "app/resources/compat"),
        (
            "mpg.app/Contents/MacOS/mpd",
            "mpg.app/Contents/Resources/compat",
        ),
    ] {
        let root = tempfile::tempdir().unwrap();
        let executable = root.path().join(executable);
        let packaged = root.path().join(relative);
        let development = root.path().join("source/packages/compat");
        install_shim(&packaged);
        install_shim(&development);
        let resolved = resolve_python_shim(PythonShimLocations {
            executable: Some(&executable),
            development: Some(&development),
            ..Default::default()
        })
        .unwrap();
        assert_eq!(resolved, packaged);
    }
}

#[test]
fn python_bridge_finds_linux_prefix_appimage_and_system_resource_layouts() {
    for (layout, name) in [
        ("prefix", "mpg"),
        ("prefix", "MoviePilot Desktop"),
        ("prefix", "moviepilot-desktop"),
        ("appimage", "mpg"),
        ("system", "mpg"),
    ] {
        let root = tempfile::tempdir().unwrap();
        let executable = root.path().join("prefix/usr/bin/mpd");
        let appdir = root.path().join("AppImage-mount");
        let library = root.path().join("system/usr/lib");
        let packaged = match layout {
            "prefix" => root.path().join("prefix/usr/lib").join(name).join("compat"),
            "appimage" => appdir.join("usr/lib").join(name).join("compat"),
            "system" => library.join(name).join("compat"),
            _ => unreachable!(),
        };
        install_shim(&packaged);
        let resolved = resolve_python_shim(PythonShimLocations {
            executable: Some(&executable),
            linux_appdir: (layout == "appimage").then_some(appdir.as_path()),
            linux_system_lib: Some(&library),
            ..Default::default()
        })
        .unwrap();
        assert_eq!(resolved, packaged);
    }
}

#[test]
fn python_bridge_explicit_override_is_validated_and_missing_packages_fail_clearly() {
    let root = tempfile::tempdir().unwrap();
    let custom = root.path().join("custom-compat");
    let development = root.path().join("source/packages/compat");
    install_shim(&custom);
    install_shim(&development);
    let resolved = resolve_python_shim(PythonShimLocations {
        override_path: Some(&custom),
        development: Some(&development),
        ..Default::default()
    })
    .unwrap();
    assert_eq!(resolved, custom);
    let missing = root.path().join("missing-override");
    assert_eq!(
        resolve_python_shim(PythonShimLocations {
            override_path: Some(&missing),
            development: Some(&development),
            ..Default::default()
        })
        .unwrap_err()
        .code,
        "plugin_runtime"
    );
    assert_eq!(
        resolve_python_shim(PythonShimLocations::default())
            .unwrap_err()
            .code,
        "plugin_runtime"
    );
    // A directory alone cannot masquerade as an installed host package.
    let empty = PathBuf::from(root.path()).join("empty");
    fs::create_dir_all(&empty).unwrap();
    assert!(resolve_python_shim(PythonShimLocations {
        development: Some(&empty),
        ..Default::default()
    })
    .is_err());
}

#[test]
fn python_ranges_accept_bounded_comparators() {
    let constraints = python_requirement(">=3.10,<3.15").unwrap();
    assert_eq!(constraints, vec![('G', (3, 10)), ('<', (3, 15))]);
    assert!(python_requirement(">=3.10.1").is_ok());
    assert!(python_requirement("").is_err());
    assert!(python_requirement(">=3").is_err());
    assert!(python_requirement("~=3.10").is_err());
}

#[test]
fn python_version_check_reports_a_missing_interpreter() {
    let error =
        validate_python_version(Path::new("definitely-not-a-python"), Some(">=3.10")).unwrap_err();
    assert_eq!(error.code, "plugin_runtime");
}
