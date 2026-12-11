use super::{fs, Path, PathBuf, Result};

pub(super) struct Disc {
    pub root: PathBuf,
    pub video: PathBuf,
    pub files: Vec<PathBuf>,
}

fn named(path: &Path, name: &str) -> bool {
    path.file_name()
        .and_then(|value| value.to_str())
        .is_some_and(|value| value.eq_ignore_ascii_case(name))
}

pub(crate) fn stream_root(path: &Path) -> Option<&Path> {
    for stream in path
        .ancestors()
        .skip(1)
        .filter(|path| named(path, "STREAM"))
    {
        let bdmv = stream.parent()?;
        if named(bdmv, "BDMV") {
            return bdmv.parent();
        }
    }
    None
}

pub(crate) fn recognition_name(path: &Path) -> &str {
    stream_root(path)
        .and_then(Path::file_name)
        .or_else(|| path.file_stem())
        .and_then(|name| name.to_str())
        .unwrap_or_default()
}

pub(super) fn has_marker(path: &Path) -> Result<bool> {
    for entry in fs::read_dir(path)? {
        let entry = entry?;
        if (named(&entry.path(), "BDMV") || named(&entry.path(), "CERTIFICATE"))
            && entry.file_type()?.is_dir()
        {
            return Ok(true);
        }
    }
    Ok(false)
}
