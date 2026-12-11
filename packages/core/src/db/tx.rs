//! Optimistic write transactions with bounded conflict retries.
use super::{codec, indexes, keys, spaces::Keyspaces, WriteFailure};
use crate::Result;
use fjall::{OptimisticTxDatabase, OptimisticWriteTx, PersistMode, Readable, Slice};
use serde::{de::DeserializeOwned, Serialize};
use std::time::Duration;

const MAX_ATTEMPTS: u32 = 8;

pub struct WriteTxn {
    pub(crate) inner: OptimisticWriteTx,
    pub(super) spaces: Keyspaces,
    pub(super) durable: bool,
    pub(super) fail: Option<WriteFailure>,
}

impl WriteTxn {
    pub fn get_raw(&self, collection: &str, id: &str) -> Result<Option<Slice>> {
        let space = self.spaces.for_collection(collection);
        self.inner
            .get(space, keys::doc(collection, id))
            .map_err(codec::map_err)
    }

    pub fn get<T: DeserializeOwned>(&self, collection: &str, id: &str) -> Result<Option<T>> {
        match self.get_raw(collection, id)? {
            Some(bytes) => Ok(Some(codec::decode(&bytes)?)),
            None => Ok(None),
        }
    }

    pub fn put<T: Serialize>(&mut self, collection: &str, id: &str, value: &T) -> Result<()> {
        if let Some(fail) = &self.fail {
            fail.check_put(collection, id)?;
        }
        let previous = self.get_raw(collection, id)?;
        let space = self.spaces.for_collection(collection).clone();
        let key = keys::doc(collection, id);
        let encoded = codec::encode(value)?;
        indexes::on_put(self, collection, id, previous.as_deref(), &encoded)?;
        self.inner.insert(&space, key, encoded);
        Ok(())
    }

    pub fn delete(&mut self, collection: &str, id: &str) -> Result<()> {
        if let Some(fail) = &self.fail {
            fail.check_delete(collection, id)?;
        }
        let previous = self.get_raw(collection, id)?;
        let space = self.spaces.for_collection(collection).clone();
        let key = keys::doc(collection, id);
        indexes::on_delete(self, collection, id, previous.as_deref())?;
        self.inner.remove(&space, key);
        Ok(())
    }

    pub fn list_ids(&self, collection: &str) -> Result<Vec<String>> {
        let space = self.spaces.for_collection(collection);
        let prefix = keys::doc_prefix(collection);
        let mut ids = Vec::new();
        for item in self.inner.prefix(space, &prefix) {
            let (key, _) = item.into_inner().map_err(codec::map_err)?;
            let key = std::str::from_utf8(&key)
                .map_err(|e| crate::AppError::new("database", e.to_string()))?;
            if let Some(id) = key.strip_prefix(&prefix) {
                ids.push(id.to_string());
            }
        }
        ids.reverse();
        Ok(ids)
    }

    pub fn list<T: DeserializeOwned>(&self, collection: &str) -> Result<Vec<T>> {
        let space = self.spaces.for_collection(collection);
        let prefix = keys::doc_prefix(collection);
        let mut values = Vec::new();
        for item in self.inner.prefix(space, &prefix) {
            let (_, value) = item.into_inner().map_err(codec::map_err)?;
            values.push(codec::decode(&value)?);
        }
        values.reverse();
        Ok(values)
    }

    pub fn clear_collection(&mut self, collection: &str) -> Result<()> {
        let ids = self.list_ids(collection)?;
        for id in ids {
            self.delete(collection, &id)?;
        }
        Ok(())
    }

    pub fn claim(&mut self, key: &str) -> Result<bool> {
        let space = self.spaces.claims.clone();
        let encoded = keys::claim(key);
        if self
            .inner
            .contains_key(&space, &encoded)
            .map_err(codec::map_err)?
        {
            return Ok(false);
        }
        self.inner.insert(&space, encoded, b"1");
        Ok(true)
    }

    pub fn unclaim(&mut self, key: &str) -> Result<()> {
        let space = self.spaces.claims.clone();
        self.inner.remove(&space, keys::claim(key));
        Ok(())
    }

    pub fn has_claim(&self, key: &str) -> Result<bool> {
        self.inner
            .contains_key(&self.spaces.claims, keys::claim(key))
            .map_err(codec::map_err)
    }

    pub fn idx_put(&mut self, key: impl AsRef<[u8]>, value: impl AsRef<[u8]>) {
        self.inner
            .insert(&self.spaces.idx, key.as_ref(), value.as_ref());
    }

    pub fn idx_remove(&mut self, key: impl AsRef<[u8]>) {
        self.inner.remove(&self.spaces.idx, key.as_ref());
    }

    pub fn idx_get(&self, key: impl AsRef<[u8]>) -> Result<Option<Slice>> {
        self.inner
            .get(&self.spaces.idx, key.as_ref())
            .map_err(codec::map_err)
    }

    pub fn idx_prefix(&self, prefix: impl AsRef<[u8]>) -> Result<Vec<(Slice, Slice)>> {
        let mut out = Vec::new();
        for item in self.inner.prefix(&self.spaces.idx, prefix.as_ref()) {
            let (key, value) = item.into_inner().map_err(codec::map_err)?;
            out.push((key, value));
        }
        Ok(out)
    }

    pub fn events(&self) -> &fjall::OptimisticTxKeyspace {
        &self.spaces.events
    }

    pub fn events_mut(&mut self) -> (&mut OptimisticWriteTx, &fjall::OptimisticTxKeyspace) {
        (&mut self.inner, &self.spaces.events)
    }

    pub fn meta_get(&self, key: &str) -> Result<Option<Slice>> {
        self.inner
            .get(&self.spaces.meta, key)
            .map_err(codec::map_err)
    }

    pub fn meta_put(&mut self, key: &str, value: impl AsRef<[u8]>) {
        self.inner.insert(&self.spaces.meta, key, value.as_ref());
    }

    pub fn set_durable(&mut self, durable: bool) {
        self.durable = durable;
    }

    pub fn scan_events_after(
        &self,
        cursor: u64,
        end: Option<u64>,
        limit: usize,
    ) -> Result<Vec<(super::events::StoredEvent, Option<serde_json::Value>)>> {
        super::events::scan_events_after(&self.inner, &self.spaces.events, cursor, end, limit)
    }

    pub fn list_webhook_receipts(&self) -> Result<Vec<super::events::WebhookReceiptRecord>> {
        super::events::list_webhook_receipts(&self.inner, &self.spaces.events)
    }
}

pub fn with_write<T>(
    db: &OptimisticTxDatabase,
    spaces: &Keyspaces,
    fail: Option<&WriteFailure>,
    mut body: impl FnMut(&mut WriteTxn) -> Result<T>,
) -> Result<T> {
    let mut attempt = 0;
    loop {
        attempt += 1;
        let mut tx = WriteTxn {
            inner: db.write_tx().map_err(codec::map_err)?,
            spaces: spaces.clone(),
            durable: false,
            fail: fail.cloned(),
        };
        let value = body(&mut tx)?;
        let durable = tx.durable;
        let inner = if durable {
            tx.inner.durability(Some(PersistMode::SyncAll))
        } else {
            tx.inner
        };
        match inner.commit().map_err(codec::map_err)? {
            Ok(()) => return Ok(value),
            Err(_conflict) => {
                if attempt >= MAX_ATTEMPTS {
                    return Err(codec::conflict());
                }
                backoff(attempt);
            }
        }
    }
}

pub fn with_write_once<T>(
    db: &OptimisticTxDatabase,
    spaces: &Keyspaces,
    fail: Option<&WriteFailure>,
    body: impl FnOnce(&mut WriteTxn) -> Result<T>,
) -> Result<T> {
    let mut body = Some(body);
    with_write(db, spaces, fail, move |tx| {
        let f = body.take().ok_or_else(|| {
            crate::AppError::new(
                "database_conflict",
                "Write transaction conflicted and cannot be safely retried.",
            )
        })?;
        f(tx)
    })
}

fn backoff(attempt: u32) {
    let millis = (1u64 << attempt.min(5)).min(32);
    let jitter = (attempt as u64).wrapping_mul(17) % 7;
    std::thread::sleep(Duration::from_millis(millis + jitter));
}
