use super::{
    connections::{document_id, error, item_collection, selected},
    Snapshot,
};
use crate::{
    models::{ServerMedia, ServerMediaArtwork, ServerMediaArtworkRequest},
    providers::media_servers::valid_id,
    service::lock,
    AppError, Engine, Result,
};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use image::{codecs::jpeg::JpegEncoder, ImageFormat, ImageReader, Limits};
use std::io::Cursor;
use tokio::sync::Semaphore;

static ARTWORK_REQUESTS: Semaphore = Semaphore::const_new(4);

impl Engine {
    pub async fn server_media_artwork(
        &self,
        request: ServerMediaArtworkRequest,
    ) -> Result<Option<ServerMediaArtwork>> {
        if !valid_id(&request.library_id) || !valid_id(&request.item_id) {
            return Err(error("server_validation"));
        }
        let _permit = ARTWORK_REQUESTS.try_acquire().map_err(|_| {
            AppError::retryable(
                "busy",
                "Several media server artwork requests are already running.",
            )
        })?;
        let target = selected(request.server_id.as_deref());
        let connection = {
            let _gate = lock(&self.server_config_gate)?;
            let connection = self.media_server_connection_on(Some(target))?;
            let snapshot = self
                .db
                .get::<Snapshot>("server_library", &document_id(target, "snapshot"))?;
            if !snapshot.is_some_and(|snapshot| snapshot.key == connection.key)
                || self
                    .db
                    .get::<ServerMedia>(
                        &item_collection(target),
                        &format!("{}:{}", request.library_id, request.item_id),
                    )?
                    .is_none()
            {
                return Ok(None);
            }
            connection
        };
        let artwork = match connection.provider.artwork(&request.item_id).await? {
            Some(bytes) => Some(
                tokio::task::spawn_blocking(move || preview(&bytes))
                    .await
                    .map_err(|_| invalid())??,
            ),
            None => None,
        };
        let _gate = lock(&self.server_config_gate)?;
        if self.media_server_connection_on(Some(target))?.key != connection.key {
            return Err(error("server_changed"));
        }
        Ok(artwork)
    }
}

fn invalid() -> AppError {
    AppError::new(
        "artwork_invalid",
        "The media server returned invalid or oversized artwork.",
    )
}

fn preview(bytes: &[u8]) -> Result<ServerMediaArtwork> {
    let format = image::guess_format(bytes).map_err(|_| invalid())?;
    if !matches!(format, ImageFormat::Jpeg | ImageFormat::Png) {
        return Err(invalid());
    }
    let mut reader = ImageReader::with_format(Cursor::new(bytes), format);
    let mut limits = Limits::default();
    limits.max_image_width = Some(4096);
    limits.max_image_height = Some(4096);
    limits.max_alloc = Some(64 * 1024 * 1024);
    reader.limits(limits);
    let image = reader.decode().map_err(|_| invalid())?;
    let image = if image.width().max(image.height()) > 720 {
        image.thumbnail(720, 720)
    } else {
        image
    };
    let (width, height) = (image.width(), image.height());
    let mut jpeg = Vec::new();
    JpegEncoder::new_with_quality(&mut jpeg, 82)
        .encode_image(&image.into_rgb8())
        .map_err(|_| invalid())?;
    Ok(ServerMediaArtwork {
        mime: "image/jpeg".into(),
        data: STANDARD.encode(jpeg),
        width,
        height,
    })
}
