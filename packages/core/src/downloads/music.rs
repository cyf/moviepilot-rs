//! Music intent guards share the same durable downloader transaction.
use crate::{models::DownloadTask, service::CachedRelease, AppError, Engine, Result};
use std::sync::atomic::AtomicBool;

#[derive(Clone, Copy)]
pub(crate) enum MusicSubmission<'a> {
    Album(&'a crate::music::acquisition::MusicSubmission),
    Recording(&'a crate::music::recording_acquisition::RecordingSubmission),
    Artist(&'a crate::music::MusicArtist),
}

impl<'a> MusicSubmission<'a> {
    pub(crate) fn check(self, engine: &Engine, cached: &CachedRelease) -> Result<()> {
        match self {
            Self::Album(context) => context.check(engine, cached),
            Self::Recording(context) => context.check(engine, cached),
            Self::Artist(_) => Ok(()),
        }
    }

    pub(crate) fn cancelled(self) -> Option<&'a AtomicBool> {
        match self {
            Self::Album(context) => context.cancelled(),
            Self::Recording(context) => context.cancelled(),
            Self::Artist(_) => None,
        }
    }

    pub(crate) fn routing_origin(self) -> Option<&'a crate::service::SiteReference> {
        match self {
            Self::Album(context) => context.routing_origin(),
            Self::Recording(context) => context.routing_origin(),
            Self::Artist(_) => None,
        }
    }

    pub(crate) fn persist(self, tx: &mut crate::db::WriteTxn, task: &DownloadTask) -> Result<()> {
        if task.media.is_some() {
            return Err(AppError::new(
                "music_acquisition_changed",
                "A music acquisition cannot be submitted as video media.",
            ));
        }
        match self {
            Self::Album(context) => {
                crate::music::acquisition::persist_association(tx, task, context)
            }
            Self::Recording(context) => {
                crate::music::recording_acquisition::persist_association(tx, task, context)
            }
            Self::Artist(artist) => tx.put("music_artist_downloads", &task.id, artist),
        }
    }
}
