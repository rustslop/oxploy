//! S3 object storage client.
//!
//! Maps to: dokploy/packages/utils/src/s3.ts (S3Provider)
//!
//! Provides `S3Service` backed by `aws-sdk-s3`. Supports AWS S3,
//! Cloudflare R2, MinIO, and any S3-compatible endpoint via custom
//! `endpoint_url`.

#![allow(
    clippy::missing_errors_doc,
    clippy::doc_markdown,
    clippy::missing_docs_in_private_items,
    clippy::redundant_closure,
    missing_docs
)]

use std::time::Duration;

use aws_sdk_s3::{
    Client,
    config::{Credentials, Region},
    error::SdkError,
    operation::{
        copy_object::CopyObjectError, delete_object::DeleteObjectError, get_object::GetObjectError,
        head_object::HeadObjectError, list_objects_v2::ListObjectsV2Error,
        put_object::PutObjectError,
    },
    primitives::ByteStream,
};
use thiserror::Error;
use tracing::instrument;

// ---------------------------------------------------------------------------
// Error type
// ---------------------------------------------------------------------------

/// Errors produced by S3 operations.
#[derive(Debug, Error)]
pub enum S3Error {
    /// The underlying AWS SDK returned an error during put_object.
    #[error("S3 put_object failed: {0}")]
    PutFailed(#[from] SdkError<PutObjectError>),

    /// The underlying AWS SDK returned an error during get_object.
    #[error("S3 get_object failed: {0}")]
    GetFailed(#[from] SdkError<GetObjectError>),

    /// The underlying AWS SDK returned an error during delete_object.
    #[error("S3 delete_object failed: {0}")]
    DeleteFailed(#[from] SdkError<DeleteObjectError>),

    /// The underlying AWS SDK returned an error during head_object.
    #[error("S3 head_object failed: {0}")]
    HeadFailed(#[from] SdkError<HeadObjectError>),

    /// The underlying AWS SDK returned an error during list_objects_v2.
    #[error("S3 list_objects_v2 failed: {0}")]
    ListFailed(#[from] SdkError<ListObjectsV2Error>),

    /// The underlying AWS SDK returned an error during copy_object.
    #[error("S3 copy_object failed: {0}")]
    CopyFailed(#[from] SdkError<CopyObjectError>),

    /// The requested object was not found.
    #[error("S3 object not found: {bucket}/{key}")]
    NotFound { bucket: String, key: String },

    /// An error occurred while reading the S3 response body.
    #[error("S3 response body read error: {0}")]
    BodyReadError(String),

    /// S3 is not yet implemented (stub).
    #[error("S3 storage is not yet implemented")]
    NotImplemented,
}

// ---------------------------------------------------------------------------
// S3Service
// ---------------------------------------------------------------------------
/// A listed S3 object with its size.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ObjectInfo {
    /// Full object key.
    pub key: String,
    /// Object size in bytes.
    pub size_bytes: u64,
}

/// S3-compatible object storage service.
///
/// Wraps an `aws-sdk-s3::Client` configured with the given credentials,
/// region, bucket, and optional custom endpoint (for MinIO / R2).
#[derive(Debug, Clone)]
pub struct S3Service {
    client: Client,
    bucket: String,
}

impl S3Service {
    /// Construct a new S3 service.
    ///
    /// # Parameters
    ///
    /// - `endpoint_url` — Custom endpoint for S3-compatible storage (e.g.
    ///   `http://minio:9000`, `https://<account-id>.r2.cloudflarestorage.com`).
    ///   Pass `None` to use the standard AWS endpoint.
    /// - `region` — AWS region or a placeholder like `auto` for some
    ///   S3-compatible providers that ignore the region.
    /// - `bucket` — Default bucket name.
    /// - `access_key` — AWS Access Key ID.
    /// - `secret_key` — AWS Secret Access Key.
    ///
    /// # Errors
    ///
    /// Returns an error if the AWS SDK configuration cannot be built (e.g.
    /// invalid endpoint URL).
    #[instrument(skip(access_key, secret_key), fields(bucket, region))]
    pub async fn new(
        endpoint_url: Option<&str>,
        region: &str,
        bucket: &str,
        access_key: &str,
        secret_key: &str,
    ) -> Result<Self, S3Error> {
        let mut loader = aws_config::defaults(aws_config::BehaviorVersion::latest())
            .region(Region::new(region.to_owned()))
            .credentials_provider(Credentials::new(
                access_key,
                secret_key,
                None,
                None,
                "oxploy-static",
            ));

        if let Some(endpoint) = endpoint_url
            && !endpoint.is_empty()
        {
            loader = loader.endpoint_url(endpoint);
        }

        let sdk_config = loader.load().await;
        let client = Client::new(&sdk_config);

        Ok(Self { client, bucket: bucket.to_owned() })
    }

    /// Return the default bucket name.
    #[must_use]
    pub fn bucket(&self) -> &str {
        &self.bucket
    }

    // -- Core CRUD ----------------------------------------------------------

    /// Upload bytes to the given key in the configured bucket.
    #[instrument(skip(self, data), fields(key, bucket = %self.bucket, size = data.len()))]
    pub async fn put_object(&self, key: &str, data: &[u8]) -> Result<(), S3Error> {
        self.client
            .put_object()
            .bucket(&self.bucket)
            .key(key)
            .body(ByteStream::from(data.to_vec()))
            .send()
            .await?;

        Ok(())
    }

    /// Download an object by key from the configured bucket.
    ///
    /// Returns the full object body as `Vec<u8>`.
    #[instrument(skip(self), fields(key, bucket = %self.bucket))]
    pub async fn get_object(&self, key: &str) -> Result<Vec<u8>, S3Error> {
        let response = self.client.get_object().bucket(&self.bucket).key(key).send().await;

        let response = match response {
            Ok(resp) => resp,
            Err(SdkError::ServiceError(err))
                if matches!(err.err(), GetObjectError::NoSuchKey(_)) =>
            {
                return Err(S3Error::NotFound { bucket: self.bucket.clone(), key: key.to_owned() });
            }
            Err(e) => return Err(e.into()),
        };

        let body =
            response.body.collect().await.map_err(|e| S3Error::BodyReadError(e.to_string()))?;

        Ok(body.into_bytes().to_vec())
    }

    /// Delete an object by key from the configured bucket.
    #[instrument(skip(self), fields(key, bucket = %self.bucket))]
    pub async fn delete_object(&self, key: &str) -> Result<(), S3Error> {
        self.client.delete_object().bucket(&self.bucket).key(key).send().await?;

        Ok(())
    }

    /// Check whether an object exists in the configured bucket.
    #[instrument(skip(self), fields(key, bucket = %self.bucket))]
    pub async fn object_exists(&self, key: &str) -> Result<bool, S3Error> {
        match self.client.head_object().bucket(&self.bucket).key(key).send().await {
            Ok(_) => Ok(true),
            Err(SdkError::ServiceError(err))
                if matches!(err.err(), HeadObjectError::NotFound(_)) =>
            {
                Ok(false)
            }
            Err(e) => Err(e.into()),
        }
    }

    // -- Extended operations ------------------------------------------------

    /// List objects under the given prefix.
    ///
    /// Returns object keys matching the prefix (up to 1 000 per call).
    /// Pass an empty prefix to list the entire bucket.
    #[instrument(skip(self), fields(prefix, bucket = %self.bucket))]
    pub async fn list_objects(&self, prefix: &str) -> Result<Vec<String>, S3Error> {
        let response =
            self.client.list_objects_v2().bucket(&self.bucket).prefix(prefix).send().await?;

        let keys: Vec<String> =
            response.contents().iter().filter_map(|obj| obj.key().map(|k| k.to_owned())).collect();

        Ok(keys)
    }

    /// List objects under the given prefix, including sizes.
    ///
    /// Used by the backup-file listing endpoint (databases-backups task 8)
    /// so the UI can show backup sizes without per-object HEAD requests.
    /// Returns `(key, size_bytes)` pairs sorted by key.
    #[instrument(skip(self), fields(prefix, bucket = %self.bucket))]
    pub async fn list_objects_with_sizes(&self, prefix: &str) -> Result<Vec<ObjectInfo>, S3Error> {
        let response =
            self.client.list_objects_v2().bucket(&self.bucket).prefix(prefix).send().await?;

        let mut objects: Vec<ObjectInfo> = response
            .contents()
            .iter()
            .filter_map(|obj| {
                let key = obj.key()?;
                Some(ObjectInfo {
                    key: key.to_owned(),
                    size_bytes: u64::try_from(obj.size().unwrap_or(0)).unwrap_or(0),
                })
            })
            .collect();
        objects.sort_by(|a, b| a.key.cmp(&b.key));
        Ok(objects)
    }

    /// Copy an object within the same bucket.
    ///
    /// Used for backup operations where a source key is duplicated under a
    /// new key.
    #[instrument(skip(self), fields(from_key, to_key, bucket = %self.bucket))]
    pub async fn copy_object(&self, from_key: &str, to_key: &str) -> Result<(), S3Error> {
        let copy_source = format!("{}/{}", self.bucket, from_key);

        self.client
            .copy_object()
            .bucket(&self.bucket)
            .key(to_key)
            .copy_source(&copy_source)
            .send()
            .await?;

        Ok(())
    }

    /// Generate a presigned URL for downloading an object.
    ///
    /// The URL is valid for the given `expires_in` duration (default 1 hour).
    /// Useful for sharing direct download links without exposing credentials.
    #[instrument(skip(self), fields(key, bucket = %self.bucket, expires_in_secs = expires_in.as_secs()))]
    pub async fn presigned_url(&self, key: &str, expires_in: Duration) -> Result<String, S3Error> {
        let presigned = self
            .client
            .get_object()
            .bucket(&self.bucket)
            .key(key)
            .presigned(
                aws_sdk_s3::presigning::PresigningConfig::builder()
                    .expires_in(expires_in)
                    .build()
                    .map_err(|e| S3Error::BodyReadError(e.to_string()))?,
            )
            .await
            .map_err(|e| S3Error::GetFailed(e))?;

        Ok(presigned.uri().to_string())
    }
}
