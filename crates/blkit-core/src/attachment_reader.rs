use object_store::{ObjectStoreExt, path::Path};

#[cfg(feature = "remote-persistence")]
use crate::postgres_store::PostgresStore;
#[cfg(feature = "local-persistence")]
use crate::store::Store;
use crate::{attachment_store::AttachmentStore, store::Attachment};

/// Worker-facing attachment metadata; object keys and bytes are intentionally excluded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttachmentMetadata {
    pub ordinal: i64,
    pub filename: String,
    pub media_type: Option<String>,
    pub byte_length: i64,
}

enum MetadataStore {
    #[cfg(feature = "local-persistence")]
    Local(Store),
    #[cfg(feature = "remote-persistence")]
    Remote(Box<PostgresStore>),
}

/// Construct with the same durable metadata database and object store used by the API.
/// Only trusted worker-side Rust callers should receive this handle.
pub struct AttachmentReader {
    metadata: MetadataStore,
    pub(crate) objects: AttachmentStore,
}

impl AttachmentReader {
    #[cfg(feature = "local-persistence")]
    pub fn local(metadata: Store, objects: AttachmentStore) -> Self {
        Self {
            metadata: MetadataStore::Local(metadata),
            objects,
        }
    }

    #[cfg(feature = "remote-persistence")]
    pub fn remote(metadata: PostgresStore, objects: AttachmentStore) -> Self {
        Self {
            metadata: MetadataStore::Remote(Box::new(metadata)),
            objects,
        }
    }

    async fn attachments(
        &self,
        instance_id: &str,
        request_id: Option<&str>,
    ) -> Result<Vec<Attachment>, String> {
        match &self.metadata {
            #[cfg(feature = "local-persistence")]
            MetadataStore::Local(store) => store.attachments(instance_id, request_id).await,
            #[cfg(feature = "remote-persistence")]
            MetadataStore::Remote(store) => store.attachments(instance_id, request_id).await,
        }
    }

    /// `None` selects start files; `Some(request_id)` selects that reply, including consumed replies.
    pub async fn list(
        &self,
        instance_id: &str,
        request_id: Option<&str>,
    ) -> Result<Vec<AttachmentMetadata>, String> {
        Ok(self
            .attachments(instance_id, request_id)
            .await?
            .into_iter()
            .map(|attachment| AttachmentMetadata {
                ordinal: attachment.ordinal,
                filename: attachment.filename,
                media_type: attachment.media_type,
                byte_length: attachment.byte_length,
            })
            .collect())
    }

    /// Read one authorised upload without materialising an unbounded response.
    #[cfg(feature = "worker")]
    pub async fn selected(
        &self,
        instance: &str,
        reply: Option<&str>,
        index: u32,
        remaining: usize,
    ) -> Result<(String, Vec<u8>), crate::inference::Reason> {
        use crate::inference::Reason;
        let item = self
            .attachments(instance, reply)
            .await
            .map_err(|_| Reason::Storage)?
            .into_iter()
            .find(|file| {
                file.ordinal == i64::from(index)
                    && file.instance_id == instance
                    && file.request_id.as_deref() == reply
            })
            .ok_or(Reason::InvalidInput)?;
        let size = usize::try_from(item.byte_length).map_err(|_| Reason::InvalidInput)?;
        if size > remaining.min(crate::inference::MAX_FILE_BYTES) {
            return Err(Reason::RequestLimit);
        }
        if !item
            .object_key
            .strip_prefix("blkit/attachments/")
            .is_some_and(|id| uuid::Uuid::parse_str(id).is_ok())
        {
            return Err(Reason::InvalidInput);
        }
        let key = Path::parse(&item.object_key).map_err(|_| Reason::Storage)?;
        let media = item.media_type.ok_or(Reason::UnsupportedMedia)?;
        let bytes = self.bounded(&key, size).await?;
        if !crate::inference::valid_media(&media, &bytes) {
            return Err(Reason::UnsupportedMedia);
        }
        Ok((media, bytes))
    }

    #[cfg(feature = "worker")]
    pub(crate) async fn bounded(
        &self,
        key: &Path,
        size: usize,
    ) -> Result<Vec<u8>, crate::inference::Reason> {
        use crate::inference::Reason;
        let metadata = self
            .objects
            .object_store()
            .head(key)
            .await
            .map_err(|_| Reason::Storage)?;
        if metadata.size != size as u64 {
            return Err(Reason::InvalidInput);
        }
        let mut bytes = Vec::with_capacity(size);
        while bytes.len() < size {
            let start = bytes.len();
            let end = size.min(start + 65536);
            let chunk = self
                .objects
                .object_store()
                .get_range(key, start as u64..end as u64)
                .await
                .map_err(|_| Reason::Storage)?;
            if chunk.len() != end - start {
                return Err(Reason::InvalidInput);
            }
            bytes.extend_from_slice(&chunk);
        }
        Ok(bytes)
    }

    /// Missing metadata returns `None`; a missing/unreadable stored object is an error, not an absent file.
    pub async fn read(
        &self,
        instance_id: &str,
        request_id: Option<&str>,
        ordinal: i64,
    ) -> Result<Option<Vec<u8>>, String> {
        let Some(attachment) = self
            .attachments(instance_id, request_id)
            .await?
            .into_iter()
            .find(|attachment| attachment.ordinal == ordinal)
        else {
            return Ok(None);
        };
        let key = Path::parse(&attachment.object_key)
            .map_err(|_| "invalid attachment object key".to_owned())?;
        let result = self
            .objects
            .object_store()
            .get(&key)
            .await
            .map_err(|error| match error {
                object_store::Error::NotFound { .. } => "attachment object missing".to_owned(),
                _ => "attachment object read failed".to_owned(),
            })?;
        let bytes = result
            .bytes()
            .await
            .map_err(|_| "attachment content read failed".to_owned())?;
        Ok(Some(bytes.to_vec()))
    }
}
