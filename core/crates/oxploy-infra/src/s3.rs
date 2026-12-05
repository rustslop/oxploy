//! S3 object storage client.
//!
//! Maps to: dokploy/packages/utils/src/s3.ts (S3Provider)
//!
//! Provides `S3Service` backed by `aws-sdk-s3`. Supports AWS S3,
//! Cloudflare R2, MinIO, and any S3-compatible endpoint via custom
//! `endpoint_url`.

#![allow(missing_docs)]

use std::time::Duration;

use aws_sdk_s3::{
    Client,
    config::{Credentials, Region, RequestChecksumCalculation, ResponseChecksumValidation},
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

    /// A multipart upload step failed.
    #[error("S3 multipart upload failed: {0}")]
    MultipartFailed(String),

    /// The destination keeps in `additional_flags` something the client cannot
    /// read: not a list of the flags it reads.
    #[error("the destination's additional_flags cannot be read: {0}")]
    UnreadableFlag(String),

    /// A Bunny Storage destination has no endpoint of its own and names a
    /// region where Bunny has no S3 endpoint.
    #[error("Bunny Storage has no S3 endpoint in the region '{region}'")]
    UnknownBunnyRegion { region: String },
}

/// A `provider` a destination names that the S3 client builds itself for.
///
/// The `provider` of a destination is a label the client does not read: the
/// endpoint and the region say where a destination is. A name in here is the
/// exception, for a store whose S3 service needs a client set up its own way.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Provider {
    /// Bunny Storage, through its S3-compatible API. The access key is the
    /// name of the storage zone and the secret key its password.
    Bunny,
}

impl Provider {
    /// The regions of Bunny Storage that have an S3 endpoint, as its dashboard
    /// writes them: Frankfurt, New York, Singapore, London, Stockholm, Los
    /// Angeles, Johannesburg and Sydney.
    pub const BUNNY_REGIONS: [&'static str; 8] = ["de", "ny", "sg", "uk", "se", "la", "jh", "syd"];

    /// The provider `name` names, when the client builds its client itself.
    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        match name.trim().to_ascii_lowercase().as_str() {
            "bunny" => Some(Self::Bunny),
            _ => None,
        }
    }

    /// The S3 endpoint of Bunny Storage in `region`, `https://de-s3.storage.bunnycdn.com`, or
    /// `None` where Bunny has none.
    #[must_use]
    pub fn bunny_endpoint(region: &str) -> Option<String> {
        let region = region.trim().to_ascii_lowercase();
        Self::BUNNY_REGIONS
            .contains(&region.as_str())
            .then(|| format!("https://{region}-s3.storage.bunnycdn.com"))
    }
}

/// A flag a destination keeps in `additional_flags`.
///
/// The client reads a closed set of them. A flag outside that set is refused
/// when a destination is saved, so none is stored and then ignored.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AdditionalFlag {
    /// `--s3-force-path-style`: the bucket is a path of the URL
    /// (`endpoint/bucket/key`) and not a subdomain of it (`bucket.endpoint/key`),
    /// which is how a self-hosted S3 server on one name usually wants it.
    ForcePathStyle,
    /// `--s3-checksums-when-required`: a request carries a checksum, and a
    /// response is checked for one, only where the operation requires it. An S3
    /// server that has no use for the checksums the SDK adds by default is
    /// asked for none.
    ChecksumsWhenRequired,
}

impl AdditionalFlag {
    /// Every flag the client reads, as it is written in `additional_flags`.
    const NAMES: [&'static str; 2] = ["--s3-force-path-style", "--s3-checksums-when-required"];

    /// The flag written `name` in `additional_flags`, if the client reads it.
    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "--s3-force-path-style" => Some(Self::ForcePathStyle),
            "--s3-checksums-when-required" => Some(Self::ChecksumsWhenRequired),
            _ => None,
        }
    }

    /// The flags a destination keeps in its `additional_flags` column.
    ///
    /// The column is `None`, or a JSON list of their names.
    ///
    /// # Errors
    ///
    /// Returns what is wrong with the value when it is not a list of strings,
    /// or when the client reads none of its flags.
    pub fn read_stored(stored: Option<&serde_json::Value>) -> Result<Vec<Self>, String> {
        let Some(stored) = stored else {
            return Ok(Vec::new());
        };
        let unknown =
            || format!("additional_flags must be a list made of {}", Self::NAMES.join(" and "));
        let serde_json::Value::Array(items) = stored else {
            return Err(unknown());
        };
        items
            .iter()
            .map(|item| item.as_str().and_then(Self::from_name).ok_or_else(unknown))
            .collect()
    }
}

/// Chunk size buffered per part during a streaming multipart upload (8 MiB,
/// above S3's 5 MiB minimum part size while keeping Oxploy host memory bounded).
const MULTIPART_PART_SIZE: usize = 8 * 1024 * 1024;

/// Streaming S3 uploader backed by multipart upload.
///
/// Buffers at most one part (~8 MiB) in memory on the Oxploy host, flushing
/// parts to S3 as chunks arrive. Streams smaller than one part complete as a
/// single `PutObject` request without initiating a multipart upload.
#[derive(Debug)]
pub struct S3StreamUploader {
    client: Client,
    bucket: String,
    key: String,
    upload_id: Option<String>,
    next_part_number: i32,
    parts: Vec<aws_sdk_s3::types::CompletedPart>,
    buffer: Vec<u8>,
    total_bytes: u64,
}

impl S3StreamUploader {
    fn new(client: Client, bucket: String, key: String) -> Self {
        Self {
            client,
            bucket,
            key,
            upload_id: None,
            next_part_number: 1,
            parts: Vec::new(),
            buffer: Vec::new(),
            total_bytes: 0,
        }
    }

    /// Feed a chunk of bytes into the upload stream.
    ///
    /// Flushes a multipart part to S3 once the buffer reaches
    /// [`MULTIPART_PART_SIZE`].
    pub async fn write_chunk(&mut self, chunk: &[u8]) -> Result<(), S3Error> {
        if chunk.is_empty() {
            return Ok(());
        }
        self.buffer.extend_from_slice(chunk);
        self.total_bytes = self.total_bytes.saturating_add(chunk.len() as u64);
        if self.buffer.len() >= MULTIPART_PART_SIZE {
            self.flush_part().await?;
        }
        Ok(())
    }

    async fn flush_part(&mut self) -> Result<(), S3Error> {
        if self.buffer.is_empty() {
            return Ok(());
        }
        let upload_id = if let Some(id) = self.upload_id.as_deref() {
            id.to_owned()
        } else {
            let created = self
                .client
                .create_multipart_upload()
                .bucket(&self.bucket)
                .key(&self.key)
                .send()
                .await
                .map_err(|e| S3Error::MultipartFailed(format!("create_multipart_upload: {e}")))?;
            let id = created.upload_id().ok_or_else(|| {
                S3Error::MultipartFailed("create_multipart_upload returned no upload_id".into())
            })?;
            let id = id.to_owned();
            self.upload_id = Some(id.clone());
            id
        };

        let part_number = self.next_part_number;
        let data = std::mem::take(&mut self.buffer);
        let resp = self
            .client
            .upload_part()
            .bucket(&self.bucket)
            .key(&self.key)
            .upload_id(&upload_id)
            .part_number(part_number)
            .body(ByteStream::from(data))
            .send()
            .await
            .map_err(|e| S3Error::MultipartFailed(format!("upload_part {part_number}: {e}")))?;

        let completed = aws_sdk_s3::types::CompletedPart::builder()
            .part_number(part_number)
            .set_e_tag(resp.e_tag().map(str::to_owned))
            .build();
        self.parts.push(completed);
        self.next_part_number += 1;
        Ok(())
    }

    /// Finish the upload and make the object visible in S3, returning total bytes uploaded.
    pub async fn finish(mut self) -> Result<u64, S3Error> {
        if self.upload_id.is_none() {
            let data = std::mem::take(&mut self.buffer);
            self.client
                .put_object()
                .bucket(&self.bucket)
                .key(&self.key)
                .body(ByteStream::from(data))
                .send()
                .await?;
            return Ok(self.total_bytes);
        }

        if !self.buffer.is_empty() {
            self.flush_part().await?;
        }

        let upload_id = self.upload_id.take().ok_or_else(|| {
            S3Error::MultipartFailed("missing upload_id while completing multipart upload".into())
        })?;
        let multipart = aws_sdk_s3::types::CompletedMultipartUpload::builder()
            .set_parts(Some(self.parts))
            .build();

        self.client
            .complete_multipart_upload()
            .bucket(&self.bucket)
            .key(&self.key)
            .upload_id(upload_id)
            .multipart_upload(multipart)
            .send()
            .await
            .map_err(|e| S3Error::MultipartFailed(format!("complete_multipart_upload: {e}")))?;

        Ok(self.total_bytes)
    }

    /// Abort an in-progress multipart upload so no partial parts remain in S3.
    pub async fn abort(mut self) {
        if let Some(upload_id) = self.upload_id.take()
            && let Err(e) = self
                .client
                .abort_multipart_upload()
                .bucket(&self.bucket)
                .key(&self.key)
                .upload_id(&upload_id)
                .send()
                .await
        {
            tracing::warn!(
                bucket = %self.bucket,
                key = %self.key,
                upload_id = %upload_id,
                error = %e,
                "failed to abort S3 multipart upload"
            );
        }
    }
}

/// Streaming S3 object download body.
pub struct S3ObjectStream {
    body: ByteStream,
}

impl std::fmt::Debug for S3ObjectStream {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("S3ObjectStream").finish_non_exhaustive()
    }
}

impl S3ObjectStream {
    /// Convert this S3 response body into a streaming [`tokio::io::AsyncRead`].
    #[must_use]
    pub fn into_async_read(self) -> impl tokio::io::AsyncRead + Send + Unpin {
        self.body.into_async_read()
    }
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

/// The size of an object and when it was last written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ObjectSummary {
    /// Object size in bytes.
    pub size_bytes: u64,
    /// When the object was last written: seconds since the Unix epoch, as the
    /// store keeps it.
    pub last_modified_secs: Option<i64>,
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
        Self::with_flags(endpoint_url, region, bucket, access_key, secret_key, &[]).await
    }

    /// The client of a destination as it is stored: where the destination is,
    /// with the keys given decrypted, reading every flag it keeps in
    /// `additional_flags` ([`AdditionalFlag`]). What it keeps there that the
    /// client cannot read is an error and not ignored.
    ///
    /// # Errors
    ///
    /// A destination whose `provider` is Bunny Storage ([`Provider::Bunny`]) is
    /// reached at the S3 endpoint of its region when it keeps no endpoint, with
    /// the bucket as a path of the URL and no checksum beyond what the
    /// operation requires, whatever flags it keeps.
    ///
    /// Returns [`S3Error::UnreadableFlag`] when `additional_flags` is not a
    /// list of the flags the client reads, [`S3Error::UnknownBunnyRegion`] for
    /// a Bunny Storage destination in a region without an S3 endpoint, and what
    /// [`Self::new`] returns.
    #[instrument(skip(destination, access_key, secret_key), fields(bucket = %destination.bucket, region))]
    pub async fn for_destination(
        destination: &crate::db::entities::destination::Model,
        access_key: &str,
        secret_key: &str,
    ) -> Result<Self, S3Error> {
        let mut flags = AdditionalFlag::read_stored(destination.additional_flags.as_ref())
            .map_err(S3Error::UnreadableFlag)?;
        let is_bunny =
            destination.provider.as_deref().and_then(Provider::from_name) == Some(Provider::Bunny);
        let endpoint = if !destination.endpoint.is_empty() {
            destination.endpoint.clone()
        } else if is_bunny {
            Provider::bunny_endpoint(&destination.region)
                .ok_or_else(|| S3Error::UnknownBunnyRegion { region: destination.region.clone() })?
        } else {
            String::new()
        };
        if is_bunny {
            // Bunny serves the bucket as a path of the URL and has no use for
            // the checksums the SDK adds by default, so both are set here and
            // a flag the destination keeps cannot undo them.
            flags.push(AdditionalFlag::ForcePathStyle);
            flags.push(AdditionalFlag::ChecksumsWhenRequired);
        }
        Self::with_flags(
            (!endpoint.is_empty()).then_some(endpoint.as_str()),
            &destination.region,
            &destination.bucket,
            access_key,
            secret_key,
            &flags,
        )
        .await
    }

    /// [`Self::new`] with the flags of the destination applied to the client.
    async fn with_flags(
        endpoint_url: Option<&str>,
        region: &str,
        bucket: &str,
        access_key: &str,
        secret_key: &str,
        flags: &[AdditionalFlag],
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
        let mut config = aws_sdk_s3::Config::from(&sdk_config).to_builder();
        for flag in flags {
            config = match flag {
                AdditionalFlag::ForcePathStyle => config.force_path_style(true),
                AdditionalFlag::ChecksumsWhenRequired => config
                    .request_checksum_calculation(RequestChecksumCalculation::WhenRequired)
                    .response_checksum_validation(ResponseChecksumValidation::WhenRequired),
            };
        }
        let client = Client::from_conf(config.build());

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

    /// Start a streaming upload to `key` without buffering the whole payload in memory.
    #[must_use]
    pub fn start_stream_upload(&self, key: &str) -> S3StreamUploader {
        S3StreamUploader::new(self.client.clone(), self.bucket.clone(), key.to_owned())
    }

    /// Open a streaming download for `key` from the configured bucket.
    #[instrument(skip(self), fields(key, bucket = %self.bucket))]
    pub async fn get_object_stream(&self, key: &str) -> Result<S3ObjectStream, S3Error> {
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

        Ok(S3ObjectStream { body: response.body })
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

    /// The size of the object at `key`, or `None` when there is none.
    #[instrument(skip(self), fields(key, bucket = %self.bucket))]
    pub async fn object_size(&self, key: &str) -> Result<Option<u64>, S3Error> {
        match self.client.head_object().bucket(&self.bucket).key(key).send().await {
            Ok(head) => Ok(head.content_length.and_then(|length| u64::try_from(length).ok())),
            Err(SdkError::ServiceError(err))
                if matches!(err.err(), HeadObjectError::NotFound(_)) =>
            {
                Ok(None)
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

    /// Every object under the given prefix with its size, however many there
    /// are, sorted by key.
    ///
    /// [`Self::list_objects_with_sizes`] answers with one page of a thousand;
    /// a WAL archive holds more than that in a day.
    #[instrument(skip(self), fields(prefix, bucket = %self.bucket))]
    pub async fn list_every_object_with_sizes(
        &self,
        prefix: &str,
    ) -> Result<Vec<ObjectInfo>, S3Error> {
        use aws_sdk_s3::operation::list_objects_v2::ListObjectsV2Output;

        let mut objects: Vec<ObjectInfo> = Vec::new();
        let mut token: Option<String> = None;
        loop {
            let mut request = self.client.list_objects_v2().bucket(&self.bucket).prefix(prefix);
            if let Some(token) = token.as_deref() {
                request = request.continuation_token(token);
            }
            let page: ListObjectsV2Output = request.send().await?;
            for object in page.contents() {
                if let Some(key) = object.key() {
                    objects.push(ObjectInfo {
                        key: key.to_owned(),
                        size_bytes: u64::try_from(object.size().unwrap_or(0)).unwrap_or(0),
                    });
                }
            }
            if !page.is_truncated().unwrap_or(false) {
                break;
            }
            token = page.next_continuation_token().map(str::to_owned);
            if token.is_none() {
                break;
            }
        }
        objects.sort_by(|a, b| a.key.cmp(&b.key));
        Ok(objects)
    }

    /// The size and the time an object was last written, or `None` when there
    /// is no object at `key`.
    #[instrument(skip(self), fields(key, bucket = %self.bucket))]
    pub async fn object_summary(&self, key: &str) -> Result<Option<ObjectSummary>, S3Error> {
        match self.client.head_object().bucket(&self.bucket).key(key).send().await {
            Ok(head) => Ok(Some(ObjectSummary {
                size_bytes: head
                    .content_length
                    .and_then(|length| u64::try_from(length).ok())
                    .unwrap_or(0),
                last_modified_secs: head.last_modified.map(|at| at.secs()),
            })),
            Err(SdkError::ServiceError(err))
                if matches!(err.err(), HeadObjectError::NotFound(_)) =>
            {
                Ok(None)
            }
            Err(e) => Err(e.into()),
        }
    }

    /// The first `max_bytes` of the object at `key`, or `None` when there is
    /// no object there. It reads the start of a file and no more, as the
    /// header of a dump is all that is wanted of it.
    #[instrument(skip(self), fields(key, bucket = %self.bucket, max_bytes))]
    pub async fn object_head(&self, key: &str, max_bytes: u64) -> Result<Option<Vec<u8>>, S3Error> {
        let range = format!("bytes=0-{}", max_bytes.saturating_sub(1));
        let response =
            self.client.get_object().bucket(&self.bucket).key(key).range(range).send().await;
        let response = match response {
            Ok(response) => response,
            Err(SdkError::ServiceError(err))
                if matches!(err.err(), GetObjectError::NoSuchKey(_)) =>
            {
                return Err(S3Error::NotFound { bucket: self.bucket.clone(), key: key.to_owned() });
            }
            Err(e) => return Err(e.into()),
        };
        let body =
            response.body.collect().await.map_err(|e| S3Error::BodyReadError(e.to_string()))?;
        Ok(Some(body.into_bytes().to_vec()))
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
