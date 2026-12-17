//! Service control dispatcher for the registered Windows boot service.
//!
//! `sc start` requires the process to call `StartServiceCtrlDispatcherW` within
//! the first seconds and to answer control requests through a registered
//! handler. This module bridges an SCM stop/shutdown into the same graceful
//! drain that `serve_until` gives the console and systemd paths.
use super::WINDOWS_SERVICE_NAME;
use moviepilot_core::{AppError, Result};
use std::{
    ffi::c_void,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering},
        Arc, OnceLock,
    },
};
use tokio::sync::Notify;
use windows_sys::Win32::System::Services::{
    RegisterServiceCtrlHandlerExW, SetServiceStatus, StartServiceCtrlDispatcherW,
    SERVICE_ACCEPT_SHUTDOWN, SERVICE_ACCEPT_STOP, SERVICE_CONTROL_INTERROGATE,
    SERVICE_CONTROL_SHUTDOWN, SERVICE_CONTROL_STOP, SERVICE_RUNNING, SERVICE_START_PENDING,
    SERVICE_STATUS, SERVICE_STATUS_HANDLE, SERVICE_STOPPED, SERVICE_STOP_PENDING,
    SERVICE_TABLE_ENTRYW, SERVICE_WIN32_OWN_PROCESS,
};

static PROFILE: OnceLock<PathBuf> = OnceLock::new();
static STOP: OnceLock<Arc<Notify>> = OnceLock::new();
static STATUS_HANDLE: AtomicUsize = AtomicUsize::new(0);
static STATE: AtomicU32 = AtomicU32::new(SERVICE_START_PENDING);
static STOP_REQUESTED: AtomicBool = AtomicBool::new(false);

fn report(state: u32, exit_code: u32) {
    let handle = STATUS_HANDLE.load(Ordering::SeqCst);
    if handle == 0 {
        return;
    }
    STATE.store(state, Ordering::SeqCst);
    let status = SERVICE_STATUS {
        dwServiceType: SERVICE_WIN32_OWN_PROCESS,
        dwCurrentState: state,
        dwControlsAccepted: if state == SERVICE_RUNNING {
            SERVICE_ACCEPT_STOP | SERVICE_ACCEPT_SHUTDOWN
        } else {
            0
        },
        dwWin32ExitCode: exit_code,
        dwServiceSpecificExitCode: 0,
        dwCheckPoint: 0,
        dwWaitHint: 30_000,
    };
    // The handle came from RegisterServiceCtrlHandlerExW in this process.
    unsafe { SetServiceStatus(handle as SERVICE_STATUS_HANDLE, &status) };
}

unsafe extern "system" fn control(
    control: u32,
    _event_type: u32,
    _event_data: *mut c_void,
    _context: *mut c_void,
) -> u32 {
    match control {
        SERVICE_CONTROL_STOP | SERVICE_CONTROL_SHUTDOWN => {
            STOP_REQUESTED.store(true, Ordering::SeqCst);
            report(SERVICE_STOP_PENDING, 0);
            if let Some(stop) = STOP.get() {
                // Store a permit even when the daemon has not started waiting yet.
                stop.notify_one();
            }
        }
        SERVICE_CONTROL_INTERROGATE => report(STATE.load(Ordering::SeqCst), 0),
        _ => {}
    }
    0
}

unsafe extern "system" fn service_main(_argc: u32, _argv: *mut *mut u16) {
    let name = wide(WINDOWS_SERVICE_NAME);
    let handle =
        RegisterServiceCtrlHandlerExW(name.as_ptr(), Some(control), std::ptr::null::<c_void>());
    if handle.is_null() {
        return;
    }
    STATUS_HANDLE.store(handle as usize, Ordering::SeqCst);
    report(SERVICE_START_PENDING, 0);
    let stop = Arc::new(Notify::new());
    let _ = STOP.set(stop.clone());
    let Some(profile) = PROFILE.get().cloned() else {
        report(SERVICE_STOPPED, 1);
        return;
    };
    report(SERVICE_RUNNING, 0);
    if STOP_REQUESTED.load(Ordering::SeqCst) {
        stop.notify_one();
    }
    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(_) => {
            report(SERVICE_STOPPED, 1);
            return;
        }
    };
    let result = runtime.block_on(crate::host::serve_until(&profile, stop.notified(), true));
    let exit_code = match result {
        Ok(()) => 0,
        Err(error) => {
            // A clean SCM stop is exit code zero. Startup or runtime failures
            // must be nonzero so the configured failure actions can restart
            // the service and SCM does not classify a crashed daemon as a
            // successful stop.
            tracing::error!(code = %error.code, "Boot service daemon failed");
            1
        }
    };
    report(SERVICE_STOPPED, exit_code);
}

fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Run this process as the registered service. Blocks until the service stops.
pub fn run(profile: &Path) -> Result<()> {
    PROFILE.set(profile.to_path_buf()).map_err(|_| {
        AppError::new(
            "service_dispatch",
            "The service dispatcher was already started in this process.",
        )
    })?;
    let name = wide(WINDOWS_SERVICE_NAME);
    let table = [
        SERVICE_TABLE_ENTRYW {
            lpServiceName: name.as_ptr() as *mut u16,
            lpServiceProc: Some(service_main),
        },
        SERVICE_TABLE_ENTRYW {
            lpServiceName: std::ptr::null_mut(),
            lpServiceProc: None,
        },
    ];
    let started = unsafe { StartServiceCtrlDispatcherW(table.as_ptr()) };
    if started == 0 {
        return Err(AppError::new(
            "service_dispatch",
            "The service control manager did not accept this process. Install the MoviePilot service with the system installer, then start it from Services or run `sc.exe start moviepilot`.",
        ));
    }
    Ok(())
}
