//! Each attempt writes fresh private objects. Only a committed reference publishes them.
use super::{FileRef, Reason, Rendered, worker::Registry};

#[cfg(all(
    any(feature = "attachment-local", feature = "attachment-cloud"),
    any(feature = "local-persistence", feature = "remote-persistence")
))]
mod objects {
    use super::*;
    use object_store::{ObjectStoreExt, PutMode, path::Path};
    use sha2::{Digest, Sha256};
    use uuid::Uuid;
    fn hex(bytes: &[u8]) -> String {
        use std::fmt::Write;
        let mut out = String::with_capacity(2 * bytes.len());
        for b in bytes {
            let _ = write!(out, "{b:02x}");
        }
        out
    }
    impl FileRef {
        fn key(&self) -> Path {
            Path::from(format!(
                "blkit/generated/{}/{}/{}/{}",
                hex(&self.scope),
                self.activation,
                hex(&Sha256::digest(&self.port)),
                self.id
            ))
        }
    }
    impl Registry {
        pub(super) async fn write(
            &self,
            scope: [u8; 32],
            activation: u64,
            output: &Rendered,
        ) -> Result<FileRef, Reason> {
            let file = FileRef {
                id: Uuid::new_v4().to_string(),
                scope,
                digest: Sha256::digest(&output.bytes).into(),
                activation,
                port: output.port.into(),
                media: output.media.into(),
                size: output.bytes.len() as u64,
            };
            self.reader
                .as_ref()
                .ok_or(Reason::Storage)?
                .objects
                .object_store()
                .put_opts(
                    &file.key(),
                    output.bytes.clone().into(),
                    PutMode::Create.into(),
                )
                .await
                .map_err(|_| Reason::Storage)?;
            Ok(file)
        }
        pub(super) async fn read_generated(
            &self,
            file: &FileRef,
            size: usize,
        ) -> Result<Vec<u8>, Reason> {
            if Uuid::parse_str(&file.id).is_err() {
                return Err(Reason::InvalidInput);
            }
            let bytes = self
                .reader
                .as_ref()
                .ok_or(Reason::Storage)?
                .bounded(&file.key(), size)
                .await?;
            if <[u8; 32]>::from(Sha256::digest(&bytes)) != file.digest
                || !crate::inference::valid_media(&file.media, &bytes)
            {
                return Err(Reason::InvalidInput);
            }
            Ok(bytes)
        }
        pub(super) async fn remove_generated(&self, files: &[FileRef]) {
            if let Some(reader) = &self.reader {
                for file in files {
                    let _ = reader.objects.object_store().delete(&file.key()).await;
                }
            }
        }
    }
}

impl Registry {
    /// An error can mean that a successful commit lost its acknowledgement.
    /// Only a definite rejection allows us to remove the private objects.
    pub(crate) async fn settle(
        &self,
        files: &[FileRef],
        committed: Result<bool, String>,
    ) -> Result<(), String> {
        if committed? {
            return Ok(());
        }
        self.discard(files).await;
        Err("lost claim before checkpoint".into())
    }

    pub(crate) async fn discard(&self, files: &[FileRef]) {
        #[cfg(all(
            any(feature = "attachment-local", feature = "attachment-cloud"),
            any(feature = "local-persistence", feature = "remote-persistence")
        ))]
        self.remove_generated(files).await;
        let _ = files;
    }
    pub(crate) async fn persist(
        &self,
        scope: [u8; 32],
        activation: u64,
        outputs: &[Rendered],
    ) -> Result<Vec<FileRef>, Reason> {
        if outputs.is_empty() {
            return Ok(Vec::new());
        }
        let _ = (scope, activation);
        #[cfg(all(
            any(feature = "attachment-local", feature = "attachment-cloud"),
            any(feature = "local-persistence", feature = "remote-persistence")
        ))]
        if self.reader.is_some() {
            let mut files = Vec::new();
            for output in outputs {
                match self.write(scope, activation, output).await {
                    Ok(file) => files.push(file),
                    Err(reason) => {
                        self.discard(&files).await;
                        return Err(reason);
                    }
                }
            }
            return Ok(files);
        }
        Err(Reason::Storage)
    }
    pub(crate) async fn generated(
        &self,
        scope: [u8; 32],
        port: &str,
        file: &FileRef,
        remaining: usize,
    ) -> Result<(String, Vec<u8>), Reason> {
        if file.scope != scope || file.port != port {
            return Err(Reason::InvalidInput);
        }
        if file.size > remaining.min(super::MAX_DERIVED) as u64 {
            return Err(Reason::RequestLimit);
        }
        #[cfg(all(
            any(feature = "attachment-local", feature = "attachment-cloud"),
            any(feature = "local-persistence", feature = "remote-persistence")
        ))]
        if self.reader.is_some() {
            return Ok((
                file.media.clone(),
                self.read_generated(file, file.size as usize).await?,
            ));
        }
        Err(Reason::Storage)
    }
}

#[cfg(all(test, feature = "attachment-local", feature = "local-persistence"))]
mod tests {
    use super::*;
    use crate::{
        attachment_reader::AttachmentReader, attachment_store::AttachmentStore, store::Store,
    };
    #[tokio::test]
    async fn generated_objects_survive_ambiguous_acknowledgements() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("db");
        let root = dir.path().join("objects");
        let objects = AttachmentStore::local(&db, Some(&root)).await.unwrap();
        let registry = Registry::default().with_reader(AttachmentReader::local(
            Store::open(&db).await.unwrap(),
            objects,
        ));
        let rendered = [Rendered {
            port: "a",
            media: "text/plain",
            bytes: b"private".to_vec(),
        }];
        let scope = [1; 32];
        let first = registry.persist(scope, 1, &rendered).await.unwrap();
        let next = registry.persist(scope, 1, &rendered).await.unwrap();
        assert_ne!(first, next);
        assert!(
            registry
                .settle(&first, Err("lost acknowledgement".into()))
                .await
                .is_err()
        );
        assert!(registry.settle(&next, Ok(false)).await.is_err());
        assert!(registry.generated(scope, "a", &next[0], 16).await.is_err());
        assert_eq!(
            registry
                .generated(scope, "a", &first[0], 16)
                .await
                .unwrap()
                .1,
            b"private"
        );
        assert_eq!(
            registry.generated(scope, "b", &first[0], 16).await,
            Err(Reason::InvalidInput)
        );
        assert_eq!(
            registry.generated([2; 32], "a", &first[0], 16).await,
            Err(Reason::InvalidInput)
        );
        let mut forged = first[0].clone();
        forged.digest[0] ^= 1;
        assert_eq!(
            registry.generated(scope, "a", &forged, 16).await,
            Err(Reason::InvalidInput)
        );
        registry.discard(&first).await;
        std::fs::rename(root.join("blkit/generated"), root.join("old")).unwrap();
        std::fs::write(root.join("blkit/generated"), "blocked").unwrap();
        assert_eq!(
            registry.persist(scope, 1, &rendered).await,
            Err(Reason::Storage)
        );
    }
}
