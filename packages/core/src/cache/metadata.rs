use super::{CachePolicy, MemoryCache};
use crate::{models::*, providers::MetadataProvider, AppError, Result};
use async_trait::async_trait;
use std::{sync::Arc, time::Duration};

#[derive(Clone, Hash, PartialEq, Eq)]
enum Request {
    Imdb(String, String, String),
    Discover(String, String, String),
    Details(u32, String, String),
    RichDetails(u32, String, String),
    Season(u32, u32, String),
}

#[derive(Clone)]
enum Response {
    List(Vec<Media>),
    Details(Box<Media>),
    RichDetails(Box<MediaMetadata>),
    Season(Box<SeasonMetadata>),
}

pub(crate) struct MetadataCache(MemoryCache<(Arc<str>, Arc<Request>), Response>);

impl MetadataCache {
    pub(crate) fn new(policy: Arc<CachePolicy>) -> Self {
        Self(MemoryCache::new(policy, 1024, Duration::from_secs(300)))
    }

    pub(crate) fn clear(&self) {
        self.0.clear();
    }
}

pub(crate) struct CachedMetadata {
    provider: Box<dyn MetadataProvider>,
    scope: Arc<str>,
    generation: Option<u64>,
    cache: Arc<MetadataCache>,
}

impl CachedMetadata {
    pub(crate) fn new(
        provider: Box<dyn MetadataProvider>,
        scope: Arc<str>,
        generation: Option<u64>,
        cache: Arc<MetadataCache>,
    ) -> Self {
        Self {
            provider,
            scope,
            generation,
            cache,
        }
    }

    async fn fetch(&self, request: Request) -> Result<Response> {
        let request = Arc::new(request);
        self.cache
            .0
            .get_or_fetch(
                self.generation,
                (self.scope.clone(), request.clone()),
                async {
                    Ok(match request.as_ref() {
                        Request::Imdb(imdb, kind, language) => {
                            Response::List(self.provider.find_by_imdb(imdb, kind, language).await?)
                        }
                        Request::Discover(query, kind, language) => {
                            Response::List(self.provider.discover(query, kind, language).await?)
                        }
                        Request::Details(id, kind, language) => Response::Details(Box::new(
                            self.provider.details(*id, kind, language).await?,
                        )),
                        Request::RichDetails(id, kind, language) => Response::RichDetails(
                            Box::new(self.provider.rich_details(*id, kind, language).await?),
                        ),
                        Request::Season(id, season, language) => Response::Season(Box::new(
                            self.provider.season(*id, *season, language).await?,
                        )),
                    })
                },
            )
            .await
    }
}

fn invalid_response() -> AppError {
    AppError::new("internal", "Unexpected cached metadata response type.")
}

#[async_trait]
impl MetadataProvider for CachedMetadata {
    async fn find_by_imdb(&self, imdb: &str, kind: &str, language: &str) -> Result<Vec<Media>> {
        match self
            .fetch(Request::Imdb(imdb.into(), kind.into(), language.into()))
            .await?
        {
            Response::List(value) => Ok(value),
            _ => Err(invalid_response()),
        }
    }

    async fn discover(&self, query: &str, kind: &str, language: &str) -> Result<Vec<Media>> {
        match self
            .fetch(Request::Discover(
                query.into(),
                kind.into(),
                language.into(),
            ))
            .await?
        {
            Response::List(value) => Ok(value),
            _ => Err(invalid_response()),
        }
    }

    async fn details(&self, id: u32, kind: &str, language: &str) -> Result<Media> {
        match self
            .fetch(Request::Details(id, kind.into(), language.into()))
            .await?
        {
            Response::Details(value) => Ok(*value),
            _ => Err(invalid_response()),
        }
    }

    async fn rich_details(&self, id: u32, kind: &str, language: &str) -> Result<MediaMetadata> {
        match self
            .fetch(Request::RichDetails(id, kind.into(), language.into()))
            .await?
        {
            Response::RichDetails(value) => Ok(*value),
            _ => Err(invalid_response()),
        }
    }

    async fn season(&self, id: u32, season: u32, language: &str) -> Result<SeasonMetadata> {
        match self
            .fetch(Request::Season(id, season, language.into()))
            .await?
        {
            Response::Season(value) => Ok(*value),
            _ => Err(invalid_response()),
        }
    }
}
