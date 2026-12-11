//! Windows daemon launch deliberately inherits no handles. A regular std
//! process spawn can keep the client's captured pipes alive after it exits.
use crate::LaunchSpec;
use std::{
    ffi::OsStr,
    io,
    os::windows::{
        ffi::OsStrExt,
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
    path::Path,
};
use windows_sys::Win32::{
    Foundation::{CloseHandle, WAIT_FAILED, WAIT_OBJECT_0, WAIT_TIMEOUT},
    System::Threading::{
        CreateProcessW, WaitForSingleObject, CREATE_NEW_PROCESS_GROUP, CREATE_NO_WINDOW, INFINITE,
        PROCESS_INFORMATION, STARTUPINFOW,
    },
};

pub(crate) struct Process {
    handle: OwnedHandle,
    pid: u32,
}

impl Process {
    pub(crate) fn id(&self) -> u32 {
        self.pid
    }
    pub(crate) fn try_wait(&mut self) -> io::Result<Option<()>> {
        match unsafe { WaitForSingleObject(self.handle.as_raw_handle(), 0) } {
            WAIT_OBJECT_0 => Ok(Some(())),
            WAIT_TIMEOUT => Ok(None),
            WAIT_FAILED => Err(io::Error::last_os_error()),
            _ => Err(io::Error::other("Unexpected daemon process wait result")),
        }
    }
    pub(crate) fn wait(&mut self) -> io::Result<()> {
        if unsafe { WaitForSingleObject(self.handle.as_raw_handle(), INFINITE) } == WAIT_OBJECT_0 {
            Ok(())
        } else {
            Err(io::Error::last_os_error())
        }
    }
}

fn wide(value: &OsStr) -> io::Result<Vec<u16>> {
    let value: Vec<_> = value.encode_wide().collect();
    if value.contains(&0) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Daemon arguments cannot contain null characters",
        ));
    }
    Ok(value)
}

fn argument(output: &mut Vec<u16>, value: &OsStr) -> io::Result<()> {
    // Quote according to CommandLineToArgvW / the Microsoft C runtime rules,
    // preserving empty arguments, backslashes, quotes and non-Unicode OS text.
    output.push(b'"' as u16);
    let mut slashes = 0;
    for character in wide(value)? {
        if character == b'\\' as u16 {
            slashes += 1;
            continue;
        }
        if character == b'"' as u16 {
            output.extend(std::iter::repeat_n(b'\\' as u16, slashes * 2 + 1));
        } else {
            output.extend(std::iter::repeat_n(b'\\' as u16, slashes));
        }
        slashes = 0;
        output.push(character);
    }
    output.extend(std::iter::repeat_n(b'\\' as u16, slashes * 2));
    output.push(b'"' as u16);
    Ok(())
}

pub(crate) fn spawn(profile: &Path, launch: &LaunchSpec) -> io::Result<Process> {
    let mut executable = wide(launch.executable.as_os_str())?;
    executable.push(0);
    let mut command = Vec::new();
    argument(&mut command, launch.executable.as_os_str())?;
    for value in launch
        .args
        .iter()
        .map(|value| value.as_os_str())
        .chain([OsStr::new("--profile"), profile.as_os_str()])
    {
        command.push(b' ' as u16);
        argument(&mut command, value)?;
    }
    if command.len() >= 32767 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Daemon command line exceeds the Windows limit",
        ));
    }
    command.push(0);
    let mut directory = wide(profile.as_os_str())?;
    directory.push(0);
    let startup = STARTUPINFOW {
        cb: std::mem::size_of::<STARTUPINFOW>() as u32,
        ..unsafe { std::mem::zeroed() }
    };
    let mut process: PROCESS_INFORMATION = unsafe { std::mem::zeroed() };
    // No inherited standard handles and no inherited parent pipe handles.
    // The entry point runs without creating a window or attaching a console.
    let created = unsafe {
        CreateProcessW(
            executable.as_ptr(),
            command.as_mut_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            0,
            CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP,
            std::ptr::null(),
            directory.as_ptr(),
            &startup,
            &mut process,
        )
    };
    if created == 0 {
        return Err(io::Error::last_os_error());
    }
    unsafe {
        CloseHandle(process.hThread);
    }
    Ok(Process {
        handle: unsafe { OwnedHandle::from_raw_handle(process.hProcess) },
        pid: process.dwProcessId,
    })
}

#[cfg(test)]
#[path = "../tests/unit/windows.rs"]
mod tests;
