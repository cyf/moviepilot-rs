use crate::models::PathMapping;
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
};

pub(super) fn free_space(directories: Vec<(String, Vec<PathMapping>)>) -> Option<f64> {
    let paths = directories
        .into_iter()
        .filter_map(|(remote, mappings)| crate::organize::map_path(&remote, &mappings).ok());
    usage(paths).map(|(_, available)| available)
}

pub(crate) fn usage(paths: impl IntoIterator<Item = PathBuf>) -> Option<(f64, f64)> {
    let mut volumes = HashMap::new();
    for local in paths {
        if local.is_dir() {
            if let Some((volume, total, available)) = volume_space(&local) {
                volumes.entry(volume).or_insert((total, available));
            }
        }
    }
    (!volumes.is_empty()).then(|| {
        volumes
            .into_values()
            .fold((0.0, 0.0), |(total, available), (capacity, free)| {
                (total + capacity as f64, available + free as f64)
            })
    })
}

#[cfg(unix)]
fn volume_space(path: &Path) -> Option<(u64, u64, u64)> {
    use std::{
        ffi::CString,
        mem::MaybeUninit,
        os::unix::{ffi::OsStrExt, fs::MetadataExt},
    };
    let volume = path.metadata().ok()?.dev();
    let path = CString::new(path.as_os_str().as_bytes()).ok()?;
    let mut stat = MaybeUninit::uninit();
    // statvfs initializes the output structure on success.
    if unsafe { libc::statvfs(path.as_ptr(), stat.as_mut_ptr()) } != 0 {
        return None;
    }
    let stat = unsafe { stat.assume_init() };
    let total =
        (u128::from(stat.f_blocks) * u128::from(stat.f_frsize)).min(u128::from(u64::MAX)) as u64;
    let available =
        (u128::from(stat.f_bavail) * u128::from(stat.f_frsize)).min(u128::from(u64::MAX)) as u64;
    Some((volume, total, available))
}

#[cfg(windows)]
fn volume_space(path: &Path) -> Option<(String, u64, u64)> {
    use std::{os::windows::ffi::OsStrExt, ptr::null_mut};
    use windows_sys::Win32::Storage::FileSystem::{GetDiskFreeSpaceExW, GetVolumePathNameW};
    let path: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    let mut volume = vec![0u16; 32_768];
    let mut available = 0;
    let mut total = 0;
    // The path is null-terminated and the buffers remain valid for both calls.
    if unsafe {
        GetVolumePathNameW(path.as_ptr(), volume.as_mut_ptr(), volume.len() as u32) == 0
            || GetDiskFreeSpaceExW(path.as_ptr(), &mut available, &mut total, null_mut()) == 0
    } {
        return None;
    }
    let end = volume.iter().position(|value| *value == 0)?;
    Some((
        String::from_utf16_lossy(&volume[..end]).to_lowercase(),
        total,
        available,
    ))
}
