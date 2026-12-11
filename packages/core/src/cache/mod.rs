//! Optional reusable reads, isolated to one engine/profile. Required operation
//! state (download handles, sessions, locks and rate limits) lives elsewhere.
mod metadata;
pub(crate) use metadata::{CachedMetadata, MetadataCache};

use crate::Result;
use moka::future::Cache;
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::{
    future::Future,
    hash::Hash,
    io::{self, Write},
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc,
    },
    time::Duration,
};

struct DigestWriter<'a>(&'a mut Sha256);

impl Write for DigestWriter<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.update(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Hash a JSON value without allocating an intermediate byte buffer.
pub(crate) fn sha256_json<T: Serialize>(
    value: &T,
) -> std::result::Result<[u8; 32], serde_json::Error> {
    let mut hasher = Sha256::new();
    serde_json::to_writer(DigestWriter(&mut hasher), value)?;
    Ok(hasher.finalize().into())
}

pub(crate) fn digest_hex(digest: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut output = String::with_capacity(digest.len() * 2);
    for byte in digest {
        output.push(char::from(HEX[usize::from(byte >> 4)]));
        output.push(char::from(HEX[usize::from(byte & 0x0f)]));
    }
    output
}

/// The low bit enables caching; the remaining bits identify a configuration
/// generation. Old requests can finish, but never populate a new generation.
pub(crate) struct CachePolicy(AtomicU64);

impl CachePolicy {
    pub(crate) fn new(enabled: bool) -> Self {
        Self(AtomicU64::new(u64::from(enabled)))
    }

    pub(crate) fn generation(&self) -> Option<u64> {
        let value = self.0.load(Ordering::Acquire);
        (value & 1 == 1).then_some(value)
    }

    pub(crate) fn is_current(&self, generation: u64) -> bool {
        self.0.load(Ordering::Acquire) == generation && generation & 1 == 1
    }

    pub(crate) fn configure(&self, enabled: bool) {
        let _ = self
            .0
            .try_update(Ordering::AcqRel, Ordering::Acquire, |value| {
                Some((value & !1).wrapping_add(2) | u64::from(enabled))
            });
    }
}

pub(crate) struct MemoryCache<K, V> {
    policy: Arc<CachePolicy>,
    values: Cache<(u64, K), V>,
}

impl<K, V> MemoryCache<K, V>
where
    K: Hash + Eq + Clone + Send + Sync + 'static,
    V: Clone + Send + Sync + 'static,
{
    pub(crate) fn new(policy: Arc<CachePolicy>, capacity: u64, ttl: Duration) -> Self {
        Self {
            policy,
            values: Cache::builder()
                .max_capacity(capacity)
                .time_to_live(ttl)
                .build(),
        }
    }

    pub(crate) fn clear(&self) {
        self.values.invalidate_all();
    }

    pub(crate) async fn entries(&self) -> Vec<(K, V)> {
        let Some(generation) = self.policy.generation() else {
            return Vec::new();
        };
        self.values.run_pending_tasks().await;
        self.values
            .iter()
            .filter(|(key, _)| key.0 == generation && self.policy.is_current(generation))
            .map(|(key, value)| (key.1.clone(), value))
            .collect()
    }

    pub(crate) async fn remove(&self, key: K) -> Option<V> {
        let generation = self.policy.generation()?;
        self.values.remove(&(generation, key)).await
    }

    pub(crate) async fn get(&self, key: K) -> Option<V> {
        let generation = self.policy.generation()?;
        let value = self.values.get(&(generation, key)).await;
        value.filter(|_| self.policy.is_current(generation))
    }

    pub(crate) async fn insert(&self, generation: u64, key: K, value: V) {
        if self.policy.is_current(generation) {
            self.values.insert((generation, key), value).await;
        }
    }

    pub(crate) async fn get_or_fetch(
        &self,
        generation: Option<u64>,
        key: K,
        fetch: impl Future<Output = Result<V>>,
    ) -> Result<V> {
        let Some(generation) = generation.filter(|value| self.policy.is_current(*value)) else {
            return fetch.await;
        };
        let key = (generation, key);
        // Moka coalesces concurrent misses, caches successes, and never stores errors.
        let result = self.values.try_get_with(key.clone(), fetch).await;
        if !self.policy.is_current(generation) {
            self.values.invalidate(&key).await;
        }
        result.map_err(|error| (*error).clone())
    }
}

#[cfg(test)]
#[path = "../../tests/unit/cache/mod.rs"]
mod tests;
