use super::{execute, Platform};
#[cfg(unix)]
use super::{LINUX_GROUP, LINUX_USER, MACOS_GROUP, MACOS_USER};
use moviepilot_core::{AppError, Result};
use std::process::Command;

const WINDOWS_GROUP: &str = "MoviePilot";

pub fn provision_account() -> Result<()> {
    super::require_privileges()?;
    match super::detect_platform() {
        Platform::Windows => {
            if !command_succeeds("net.exe", &["localgroup", WINDOWS_GROUP]) {
                execute("net.exe", &["localgroup", WINDOWS_GROUP, "/add"])?;
            }
            Ok(())
        }
        Platform::Linux => linux(),
        Platform::MacOS => macos(),
        Platform::Other => Err(AppError::new(
            "service_unsupported",
            "System package service registration is unavailable on this platform.",
        )),
    }
}

fn command_succeeds(program: &str, args: &[&str]) -> bool {
    Command::new(program)
        .args(args)
        .output()
        .is_ok_and(|output| output.status.success())
}

#[cfg(unix)]
fn linux() -> Result<()> {
    if super::unix_group(LINUX_GROUP).is_err() {
        if !command_succeeds("groupadd", &["--system", LINUX_GROUP]) {
            execute("addgroup", &["-S", LINUX_GROUP])?;
        }
    }
    if super::unix_user(LINUX_USER).is_err() {
        let profile = super::machine_profile()?;
        let home = super::text(profile.as_os_str())?;
        if !command_succeeds(
            "useradd",
            &[
                "--system",
                "--gid",
                LINUX_GROUP,
                "--home-dir",
                &home,
                "--no-create-home",
                "--shell",
                "/bin/false",
                LINUX_USER,
            ],
        ) {
            execute(
                "adduser",
                &[
                    "-S",
                    "-D",
                    "-H",
                    "-G",
                    LINUX_GROUP,
                    "-h",
                    &home,
                    "-s",
                    "/bin/false",
                    LINUX_USER,
                ],
            )?;
        }
    }
    Ok(())
}

#[cfg(unix)]
fn macos() -> Result<()> {
    let group_record = format!("/Groups/{MACOS_GROUP}");
    let user_record = format!("/Users/{MACOS_USER}");
    if super::unix_group(MACOS_GROUP).is_err() {
        let gid = free_macos_id("/Groups", "PrimaryGroupID")?;
        execute(
            "/usr/bin/dscl",
            &[".", "-create", &group_record, "PrimaryGroupID", &gid],
        )?;
        execute(
            "/usr/bin/dscl",
            &[".", "-create", &group_record, "RealName", "MoviePilot"],
        )?;
    }
    if super::unix_user(MACOS_USER).is_err() {
        let uid = free_macos_id("/Users", "UniqueID")?;
        let gid = super::unix_group(MACOS_GROUP)?.to_string();
        let profile = super::machine_profile()?;
        let home = super::text(profile.as_os_str())?;
        for (attribute, value) in [
            ("PrimaryGroupID", gid.as_str()),
            ("UniqueID", uid.as_str()),
            ("NFSHomeDirectory", home.as_str()),
            ("UserShell", "/usr/bin/false"),
            ("IsHidden", "1"),
        ] {
            execute(
                "/usr/bin/dscl",
                &[".", "-create", &user_record, attribute, value],
            )?;
        }
    }
    Ok(())
}

#[cfg(unix)]
fn free_macos_id(collection: &str, attribute: &str) -> Result<String> {
    let list = execute("/usr/bin/dscl", &[".", "-list", collection, attribute])?;
    let assigned: std::collections::HashSet<u32> = String::from_utf8_lossy(&list.stdout)
        .lines()
        .filter_map(|line| line.split_whitespace().last()?.parse().ok())
        .collect();
    (200..500)
        .rev()
        .find(|id| !assigned.contains(id))
        .map(|id| id.to_string())
        .ok_or_else(|| {
            AppError::new(
                "service_account",
                "No system ID is available for MoviePilot.",
            )
        })
}

#[cfg(not(unix))]
fn linux() -> Result<()> {
    Err(AppError::new(
        "service_unsupported",
        "Linux accounts require a Linux host.",
    ))
}

#[cfg(not(unix))]
fn macos() -> Result<()> {
    Err(AppError::new(
        "service_unsupported",
        "macOS accounts require a macOS host.",
    ))
}
