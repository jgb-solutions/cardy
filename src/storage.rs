//! Where finished files go: any S3-compatible bucket (R2, IDrive e2, AWS S3),
//! or a local folder for tests and demos. Both sit behind `object_store`'s
//! `ObjectStore` trait, so features only see `Storage`.
//!
//! Files are immutable: a key is a content hash of everything that made the
//! file, so a file is written once and never changed. That is why `exists`
//! (one HEAD) is enough to skip work, and why the files can be cached forever.

use std::{sync::Arc, time::Duration};

use bytes::Bytes;
use object_store::{
    Attribute, Attributes, ClientOptions, ObjectStore, ObjectStoreExt, PutOptions, PutPayload,
    RetryConfig, aws::AmazonS3Builder, local::LocalFileSystem, path::Path,
};

use crate::config::StorageConfig;

/// Files never change once written (their key is their content hash).
pub const IMMUTABLE: &str = "public, max-age=31536000, immutable";

#[derive(Debug, thiserror::Error)]
pub enum StorageError {
    #[error("storage setup: {0}")]
    Setup(String),
    #[error("storage: {0}")]
    Backend(String),
    #[error("storage call timed out")]
    Timeout,
}

#[derive(Clone)]
pub struct Storage {
    store: Arc<dyn ObjectStore>,
    public_base_url: String,
    /// The local backend refuses object attributes (content type, cache control).
    attributes: bool,
    timeout: Duration,
}

impl std::fmt::Debug for Storage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Storage")
            .field("public_base_url", &self.public_base_url)
            .finish_non_exhaustive()
    }
}

impl Storage {
    pub fn from_config(
        config: &StorageConfig,
        public_base_url: &str,
        timeout: Duration,
    ) -> Result<Self, StorageError> {
        let (store, attributes): (Arc<dyn ObjectStore>, bool) = match config {
            StorageConfig::S3 {
                endpoint,
                region,
                bucket,
                access_key_id,
                secret_access_key,
            } => {
                let mut b = AmazonS3Builder::new()
                    .with_region(region)
                    .with_bucket_name(bucket)
                    .with_access_key_id(access_key_id)
                    .with_secret_access_key(secret_access_key)
                    .with_client_options(
                        ClientOptions::new()
                            .with_timeout(timeout)
                            .with_connect_timeout(Duration::from_secs(3)),
                    )
                    .with_retry(RetryConfig {
                        max_retries: 2,
                        retry_timeout: timeout,
                        ..RetryConfig::default()
                    });
                if let Some(endpoint) = endpoint {
                    // R2 and most S3-compatible stores want path-style URLs.
                    b = b
                        .with_endpoint(endpoint)
                        .with_virtual_hosted_style_request(false)
                        .with_allow_http(endpoint.starts_with("http://"));
                }
                let s3 = b.build().map_err(|e| StorageError::Setup(e.to_string()))?;
                (Arc::new(s3), true)
            }
            StorageConfig::Local { dir } => {
                std::fs::create_dir_all(dir).map_err(|e| StorageError::Setup(e.to_string()))?;
                let fs = LocalFileSystem::new_with_prefix(dir)
                    .map_err(|e| StorageError::Setup(e.to_string()))?;
                (Arc::new(fs), false)
            }
        };
        Ok(Self {
            store,
            public_base_url: public_base_url.trim_end_matches('/').to_owned(),
            attributes,
            timeout,
        })
    }

    /// Public URL of a key, on the bucket's own domain.
    pub fn url(&self, key: &str) -> String {
        format!("{}/{key}", self.public_base_url)
    }

    /// One HEAD request: does this key exist?
    pub async fn exists(&self, key: &str) -> Result<bool, StorageError> {
        let path = Path::from(key);
        match tokio::time::timeout(self.timeout, self.store.head(&path)).await {
            Err(_) => Err(StorageError::Timeout),
            Ok(Ok(_)) => Ok(true),
            Ok(Err(object_store::Error::NotFound { .. })) => Ok(false),
            Ok(Err(e)) => Err(StorageError::Backend(e.to_string())),
        }
    }

    /// Writes an immutable file.
    pub async fn put(
        &self,
        key: &str,
        content_type: &str,
        body: Bytes,
    ) -> Result<(), StorageError> {
        let path = Path::from(key);
        let mut opts = PutOptions::default();
        if self.attributes {
            let mut attrs = Attributes::new();
            attrs.insert(Attribute::ContentType, content_type.to_owned().into());
            attrs.insert(Attribute::CacheControl, IMMUTABLE.into());
            opts.attributes = attrs;
        }
        let put = self.store.put_opts(&path, PutPayload::from(body), opts);
        match tokio::time::timeout(self.timeout, put).await {
            Err(_) => Err(StorageError::Timeout),
            Ok(Ok(_)) => Ok(()),
            Ok(Err(e)) => Err(StorageError::Backend(e.to_string())),
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn local_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let s = Storage::from_config(
            &StorageConfig::Local {
                dir: dir.path().to_path_buf(),
            },
            "https://cards.example.com/",
            Duration::from_secs(2),
        )
        .unwrap();
        let key = "app/socialcards/link/en/abc.png";
        assert!(!s.exists(key).await.unwrap());
        s.put(key, "image/png", Bytes::from_static(b"png"))
            .await
            .unwrap();
        assert!(s.exists(key).await.unwrap());
        assert_eq!(std::fs::read(dir.path().join(key)).unwrap(), b"png");
        assert_eq!(
            s.url(key),
            "https://cards.example.com/app/socialcards/link/en/abc.png"
        );
    }
}
