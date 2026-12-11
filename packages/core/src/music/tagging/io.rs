//! Cancellation and size limits also cover Lofty's whole-file rewrite buffers.
use super::failure;
use crate::Result;
use lofty::io::{Length, Truncate};
use std::{
    fs::File,
    io::{self, Read, Seek, SeekFrom, Write},
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

pub(super) const MAX_FILE_BYTES: u64 = 128 * 1024 * 1024;
const MAX_OUTPUT_BYTES: u64 = MAX_FILE_BYTES + 32 * 1024 * 1024;

pub(super) struct CheckedFile<'a> {
    pub inner: File,
    flag: &'a AtomicBool,
    deadline: Instant,
    read_bytes: u64,
}

impl<'a> CheckedFile<'a> {
    pub fn new(inner: File, flag: &'a AtomicBool) -> Result<Self> {
        if inner.metadata()?.len() > MAX_FILE_BYTES {
            return Err(failure("music_tagging_limit"));
        }
        Ok(Self {
            inner,
            flag,
            deadline: Instant::now() + Duration::from_secs(60),
            read_bytes: 0,
        })
    }
    pub fn check(&self) -> io::Result<()> {
        if self.flag.load(Ordering::Relaxed) || Instant::now() > self.deadline {
            return Err(io::Error::other("music metadata I/O stopped"));
        }
        if self.inner.metadata()?.len() > MAX_OUTPUT_BYTES {
            return Err(io::Error::other("music metadata size limit"));
        }
        Ok(())
    }
}
impl Read for CheckedFile<'_> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        self.check()?;
        let count = buffer.len().min(64 * 1024);
        let read = self.inner.read(&mut buffer[..count])?;
        self.read_bytes += read as u64;
        if self.read_bytes > MAX_OUTPUT_BYTES * 4 {
            return Err(io::Error::other("music metadata read limit"));
        }
        Ok(read)
    }
}
impl Write for CheckedFile<'_> {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        self.check()?;
        let count = buffer.len().min(64 * 1024);
        if self.inner.stream_position()?.saturating_add(count as u64) > MAX_OUTPUT_BYTES {
            return Err(io::Error::other("music metadata output limit"));
        }
        self.inner.write(&buffer[..count])
    }
    fn flush(&mut self) -> io::Result<()> {
        self.check()?;
        self.inner.flush()
    }
}
impl Seek for CheckedFile<'_> {
    fn seek(&mut self, offset: SeekFrom) -> io::Result<u64> {
        self.check()?;
        let position = self.inner.seek(offset)?;
        if position > MAX_OUTPUT_BYTES {
            return Err(io::Error::other("music metadata seek limit"));
        }
        Ok(position)
    }
}
impl Truncate for CheckedFile<'_> {
    type Error = io::Error;
    fn truncate(&mut self, length: u64) -> io::Result<()> {
        self.check()?;
        if length > MAX_OUTPUT_BYTES {
            return Err(io::Error::other("music metadata output limit"));
        }
        self.inner.set_len(length)
    }
}
impl Length for CheckedFile<'_> {
    type Error = io::Error;
    fn len(&self) -> io::Result<u64> {
        self.check()?;
        Ok(self.inner.metadata()?.len())
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/music/tagging/io.rs"]
mod tests;
