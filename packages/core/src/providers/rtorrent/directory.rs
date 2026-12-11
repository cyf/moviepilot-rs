//! rTorrent directory setters change its configured location without moving data.
use super::{response_error, Rtorrent, Value};
use crate::{
    downloads::{directory::validate, settings::TorrentDirectoryLocation, source::normalized},
    Result,
};

fn parent(path: &str) -> Result<String> {
    let path = normalized(path);
    let (directory, _) = path.rsplit_once('/').ok_or_else(response_error)?;
    let directory = if directory.is_empty() {
        "/".to_owned()
    } else if directory.len() == 2 && directory.ends_with(':') {
        format!("{directory}/")
    } else {
        directory.to_owned()
    };
    validate(Some(&directory)).map_err(|_| response_error())?;
    Ok(directory)
}
impl Rtorrent {
    pub(super) async fn directory_location(
        &self,
        hash: &str,
        content: &str,
    ) -> Result<(String, TorrentDirectoryLocation)> {
        let params = [Value::String(hash.to_ascii_uppercase())];
        let value = self.rpc("d.directory", &params, true).await?;
        let directory = normalized(value.text().ok_or_else(response_error)?);
        validate(Some(&directory)).map_err(|_| response_error())?;
        let multi_file = match self.rpc("d.is_multi_file", &params, true).await?.integer() {
            Some(0) => false,
            Some(1) => true,
            _ => return Err(response_error()),
        };
        let save_path = if multi_file {
            parent(&directory)?
        } else {
            directory.clone()
        };
        let confirmed = if multi_file {
            normalized(content) == directory
        } else {
            parent(content).is_ok_and(|parent| parent == directory)
        };
        Ok((
            save_path,
            TorrentDirectoryLocation {
                directory,
                multi_file,
                confirmed,
            },
        ))
    }
}
