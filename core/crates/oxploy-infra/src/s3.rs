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

    /// The store cannot do what was asked of it (a local store has no
    /// download link, P08.S03).
    #[error("not supported: {0}")]
    NotSupported(String),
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

// ---------------------------------------------------------------------------
// ObjectStore: S3, or the server's own disk for a local-only backup (P08.S03)
// ---------------------------------------------------------------------------

/// The store a backup reads and writes (P08.S03).
///
/// An S3 destination, or the local disk under the data directory for a
/// backup with no destination (`destination_id` empty, BAK-016). The
/// backup and restore jobs speak this one surface to either.
#[derive(Debug, Clone)]
pub enum ObjectStore {
    /// An S3-compatible destination.
    S3(S3Service),
    /// Files under a root directory, keys as relative paths under it.
    Local(LocalStore),
}

impl ObjectStore {
    /// Whether this store is the local disk.
    #[must_use]
    pub fn is_local(&self) -> bool {
        matches!(self, Self::Local(_))
    }

    /// The bucket name, or `local` for the disk store.
    #[must_use]
    pub fn bucket(&self) -> &str {
        match self {
            Self::S3(s3) => s3.bucket(),
            Self::Local(_) => "local",
        }
    }

    /// Write one whole object.
    ///
    /// # Errors
    ///
    /// When the store cannot take the object.
    pub async fn put_object(&self, key: &str, data: &[u8]) -> Result<(), S3Error> {
        match self {
            Self::S3(s3) => s3.put_object(key, data).await,
            Self::Local(local) => local.put_object(key, data).await,
        }
    }

    /// Begin streaming one object in.
    #[must_use]
    pub fn start_stream_upload(&self, key: &str) -> StreamUploader {
        match self {
            Self::S3(s3) => StreamUploader::S3(s3.start_stream_upload(key)),
            Self::Local(local) => StreamUploader::Local(local.start_stream_upload(key)),
        }
    }

    /// Open one object for streaming out.
    ///
    /// # Errors
    ///
    /// When the object is not there or cannot be read.
    pub async fn get_object_stream(&self, key: &str) -> Result<ObjectStream, S3Error> {
        match self {
            Self::S3(s3) => s3.get_object_stream(key).await.map(ObjectStream::S3),
            Self::Local(local) => local.get_object_stream(key).await,
        }
    }

    /// Read one whole object.
    ///
    /// # Errors
    ///
    /// When the object is not there or cannot be read.
    pub async fn get_object(&self, key: &str) -> Result<Vec<u8>, S3Error> {
        match self {
            Self::S3(s3) => s3.get_object(key).await,
            Self::Local(local) => local.get_object(key).await,
        }
    }

    /// Delete one object; a missing object is not an error.
    ///
    /// # Errors
    ///
    /// When the store cannot delete it.
    pub async fn delete_object(&self, key: &str) -> Result<(), S3Error> {
        match self {
            Self::S3(s3) => s3.delete_object(key).await,
            Self::Local(local) => local.delete_object(key).await,
        }
    }

    /// The size of one object, or `None` where there is none.
    ///
    /// # Errors
    ///
    /// When the store cannot be asked.
    pub async fn object_size(&self, key: &str) -> Result<Option<u64>, S3Error> {
        match self {
            Self::S3(s3) => s3.object_size(key).await,
            Self::Local(local) => local.object_size(key).await,
        }
    }

    /// Every object under `prefix`, every page of the listing.
    ///
    /// # Errors
    ///
    /// When the store cannot be listed.
    pub async fn list_every_object_with_sizes(
        &self,
        prefix: &str,
    ) -> Result<Vec<ObjectInfo>, S3Error> {
        match self {
            Self::S3(s3) => s3.list_every_object_with_sizes(prefix).await,
            Self::Local(local) => local.list_every_object_with_sizes(prefix).await,
        }
    }

    /// The size of one object and when it was written, where there is one.
    ///
    /// # Errors
    ///
    /// When the store cannot be asked.
    pub async fn object_summary(&self, key: &str) -> Result<Option<ObjectSummary>, S3Error> {
        match self {
            Self::S3(s3) => s3.object_summary(key).await,
            Self::Local(local) => local.object_summary(key).await,
        }
    }

    /// The first `max_bytes` of one object, where there is one.
    ///
    /// # Errors
    ///
    /// When the store cannot be asked or read.
    pub async fn object_head(&self, key: &str, max_bytes: u64) -> Result<Option<Vec<u8>>, S3Error> {
        match self {
            Self::S3(s3) => s3.object_head(key, max_bytes).await,
            Self::Local(local) => local.object_head(key, max_bytes).await,
        }
    }

    /// Copy one object onto another key.
    ///
    /// # Errors
    ///
    /// When the object is not there or cannot be copied.
    pub async fn copy_object(&self, from_key: &str, to_key: &str) -> Result<(), S3Error> {
        match self {
            Self::S3(s3) => s3.copy_object(from_key, to_key).await,
            Self::Local(local) => local.copy_object(from_key, to_key).await,
        }
    }

    /// A signed download link. A local object has no link: it is on this
    /// server's disk, and the API answers so (501) where it is asked.
    ///
    /// # Errors
    ///
    /// When the store cannot sign, or is the local disk.
    pub async fn presigned_url(&self, key: &str, expires_in: Duration) -> Result<String, S3Error> {
        match self {
            Self::S3(s3) => s3.presigned_url(key, expires_in).await,
            Self::Local(_) => Err(S3Error::NotSupported(
                "a local backup has no download link: its files are on this server's disk"
                    .to_owned(),
            )),
        }
    }
}

/// A streaming upload into an [`ObjectStore`].
#[derive(Debug)]
pub enum StreamUploader {
    /// A multipart upload into S3.
    S3(S3StreamUploader),
    /// A file being written under the local store's root.
    Local(LocalUploader),
}

impl StreamUploader {
    /// Feed one chunk.
    ///
    /// # Errors
    ///
    /// When the chunk cannot be taken.
    pub async fn write_chunk(&mut self, chunk: &[u8]) -> Result<(), S3Error> {
        match self {
            Self::S3(uploader) => uploader.write_chunk(chunk).await,
            Self::Local(uploader) => uploader.write_chunk(chunk).await,
        }
    }

    /// Finish the upload; answers how many bytes it wrote.
    ///
    /// # Errors
    ///
    /// When the object cannot be completed.
    pub async fn finish(self) -> Result<u64, S3Error> {
        match self {
            Self::S3(uploader) => uploader.finish().await,
            Self::Local(uploader) => uploader.finish().await,
        }
    }

    /// Abort the upload, leaving no object behind.
    pub async fn abort(self) {
        match self {
            Self::S3(uploader) => uploader.abort().await,
            Self::Local(uploader) => uploader.abort().await,
        }
    }
}

/// A streaming download from an [`ObjectStore`].
#[derive(Debug)]
pub enum ObjectStream {
    /// An S3 response body.
    S3(S3ObjectStream),
    /// A file of the local store.
    Local(tokio::fs::File),
}

impl ObjectStream {
    /// The body as a streaming reader.
    #[must_use]
    pub fn into_async_read(self) -> Box<dyn tokio::io::AsyncRead + Send + Unpin> {
        match self {
            Self::S3(stream) => Box::new(stream.into_async_read()),
            Self::Local(file) => Box::new(file),
        }
    }
}

/// The local-disk store behind a backup with no destination (BAK-016):
/// objects are files under one root, keys are paths under it.
#[derive(Debug, Clone)]
pub struct LocalStore {
    root: std::path::PathBuf,
}

impl LocalStore {
    /// A store rooted at `root` (created on first write).
    #[must_use]
    pub fn new(root: std::path::PathBuf) -> Self {
        Self { root }
    }

    /// The root objects live under.
    #[must_use]
    pub fn root(&self) -> &std::path::Path {
        &self.root
    }

    fn not_found(key: &str) -> S3Error {
        S3Error::NotFound { bucket: "local".to_owned(), key: key.to_owned() }
    }

    /// The path of `key` under the root. A key is a path the backup jobs
    /// mint, or one a restore request names: anything that would leave the
    /// root (`..`, an absolute path, a backslash) is refused as not found.
    fn object_path(&self, key: &str) -> Result<std::path::PathBuf, S3Error> {
        let mut path = self.root.clone();
        for segment in key.split('/') {
            if segment.is_empty() || segment == "." {
                continue;
            }
            if segment == ".." || segment.contains('\\') {
                return Err(Self::not_found(key));
            }
            path.push(segment);
        }
        if path == self.root {
            return Err(Self::not_found(key));
        }
        Ok(path)
    }

    fn io_err(key: &str, error: &std::io::Error) -> S3Error {
        if error.kind() == std::io::ErrorKind::NotFound {
            Self::not_found(key)
        } else {
            S3Error::BodyReadError(format!("local object {key}: {error}"))
        }
    }

    /// Write one whole object.
    ///
    /// # Errors
    ///
    /// When the file cannot be written.
    pub async fn put_object(&self, key: &str, data: &[u8]) -> Result<(), S3Error> {
        let path = self.object_path(key)?;
        if let Some(parent) = path.parent() {
            crate::private_fs::create_dir_all(parent)
                .map_err(|e| S3Error::BodyReadError(format!("local object {key}: {e}")))?;
        }
        let written = async {
            use tokio::io::AsyncWriteExt as _;
            let mut file = tokio::fs::File::from_std(crate::private_fs::create_file(&path)?);
            file.write_all(data).await?;
            file.flush().await
        };
        written.await.map_err(|e| S3Error::BodyReadError(format!("local object {key}: {e}")))
    }

    /// Begin streaming one object in; the file is made on the first chunk.
    #[must_use]
    pub fn start_stream_upload(&self, key: &str) -> LocalUploader {
        LocalUploader {
            store: self.clone(),
            key: key.to_owned(),
            tmp_path: None,
            file: None,
            total: 0,
        }
    }

    /// Open one object for streaming out.
    ///
    /// # Errors
    ///
    /// When the object is not there or cannot be read.
    pub async fn get_object_stream(&self, key: &str) -> Result<ObjectStream, S3Error> {
        let path = self.object_path(key)?;
        let file = tokio::fs::File::open(&path).await.map_err(|e| Self::io_err(key, &e))?;
        Ok(ObjectStream::Local(file))
    }

    /// Read one whole object.
    ///
    /// # Errors
    ///
    /// When the object is not there or cannot be read.
    pub async fn get_object(&self, key: &str) -> Result<Vec<u8>, S3Error> {
        let path = self.object_path(key)?;
        tokio::fs::read(&path).await.map_err(|e| Self::io_err(key, &e))
    }

    /// Delete one object; a missing object is not an error.
    ///
    /// # Errors
    ///
    /// When the file cannot be removed for another reason.
    pub async fn delete_object(&self, key: &str) -> Result<(), S3Error> {
        let path = self.object_path(key)?;
        match tokio::fs::remove_file(&path).await {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(Self::io_err(key, &e)),
        }
    }

    /// The size of one object, or `None` where there is none.
    ///
    /// # Errors
    ///
    /// When the store cannot be asked.
    pub async fn object_size(&self, key: &str) -> Result<Option<u64>, S3Error> {
        match self.object_path(key) {
            Err(_) => Ok(None),
            Ok(path) => match tokio::fs::metadata(&path).await {
                Ok(meta) if meta.is_file() => Ok(Some(meta.len())),
                Ok(_) => Ok(None),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
                Err(e) => Err(Self::io_err(key, &e)),
            },
        }
    }

    /// Every object under `prefix`.
    ///
    /// # Errors
    ///
    /// When the store cannot be listed.
    pub async fn list_every_object_with_sizes(
        &self,
        prefix: &str,
    ) -> Result<Vec<ObjectInfo>, S3Error> {
        let base = if prefix.is_empty() {
            self.root.clone()
        } else {
            // A folder prefix may end in a slash; the path under the root is
            // the same either way, and a traversal prefix lists nothing.
            match self.object_path(prefix.trim_end_matches('/')) {
                Ok(path) => path,
                Err(_) => return Ok(Vec::new()),
            }
        };
        let mut found = Vec::new();
        collect_objects(&self.root, &base, &mut found).await;
        found.retain(|object| object.key.starts_with(prefix));
        found.sort_by(|a, b| a.key.cmp(&b.key));
        Ok(found)
    }

    /// The size of one object and when it was written, where there is one.
    ///
    /// # Errors
    ///
    /// When the store cannot be asked.
    pub async fn object_summary(&self, key: &str) -> Result<Option<ObjectSummary>, S3Error> {
        let Ok(path) = self.object_path(key) else { return Ok(None) };
        match tokio::fs::metadata(&path).await {
            Ok(meta) if meta.is_file() => Ok(Some(ObjectSummary {
                size_bytes: meta.len(),
                last_modified_secs: meta
                    .modified()
                    .ok()
                    .and_then(|at| at.duration_since(std::time::UNIX_EPOCH).ok())
                    .map(|dur| i64::try_from(dur.as_secs()).unwrap_or(i64::MAX)),
            })),
            Ok(_) => Ok(None),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(Self::io_err(key, &e)),
        }
    }

    /// The first `max_bytes` of one object, where there is one.
    ///
    /// # Errors
    ///
    /// When the store cannot be asked or read.
    pub async fn object_head(&self, key: &str, max_bytes: u64) -> Result<Option<Vec<u8>>, S3Error> {
        use tokio::io::AsyncReadExt as _;
        let Some(bytes) = self.object_size(key).await? else { return Ok(None) };
        let take = usize::try_from(bytes.min(max_bytes)).unwrap_or(usize::MAX);
        let mut file = match self.get_object_stream(key).await {
            Ok(ObjectStream::Local(file)) => file,
            Ok(ObjectStream::S3(_)) => return Ok(None),
            Err(e) => return Err(e),
        };
        let mut buf = vec![0u8; take];
        let read = file.read(&mut buf).await.map_err(|e| Self::io_err(key, &e))?;
        buf.truncate(read);
        Ok(Some(buf))
    }

    /// Copy one object onto another key.
    ///
    /// # Errors
    ///
    /// When the object is not there or cannot be copied.
    pub async fn copy_object(&self, from_key: &str, to_key: &str) -> Result<(), S3Error> {
        let data = self.get_object(from_key).await?;
        self.put_object(to_key, &data).await
    }
}

/// Every file under `dir`, as objects keyed from `root`.
async fn collect_objects(
    root: &std::path::Path,
    dir: &std::path::Path,
    found: &mut Vec<ObjectInfo>,
) {
    let Ok(mut entries) = tokio::fs::read_dir(dir).await else { return };
    while let Ok(Some(entry)) = entries.next_entry().await {
        let path = entry.path();
        if path.is_dir() {
            Box::pin(collect_objects(root, &path, found)).await;
        } else if path.is_file()
            && let Ok(meta) = entry.metadata().await
        {
            let key = path
                .strip_prefix(root)
                .map_or_else(|_| String::new(), |rel| rel.to_string_lossy().replace('\\', "/"));
            if !key.is_empty() {
                found.push(ObjectInfo { key, size_bytes: meta.len() });
            }
        }
    }
}

/// A streaming upload into a [`LocalStore`]: chunks land in a `.part` file
/// beside the object and are renamed onto it at [`LocalUploader::finish`],
/// so a reader never sees a half-written backup.
#[derive(Debug)]
pub struct LocalUploader {
    store: LocalStore,
    key: String,
    tmp_path: Option<std::path::PathBuf>,
    file: Option<tokio::fs::File>,
    total: u64,
}

impl LocalUploader {
    fn ensure_open(&mut self) -> Result<(), S3Error> {
        if self.file.is_some() {
            return Ok(());
        }
        let path = self.store.object_path(&self.key)?;
        if let Some(parent) = path.parent() {
            crate::private_fs::create_dir_all(parent)
                .map_err(|e| S3Error::BodyReadError(format!("local object {}: {e}", self.key)))?;
        }
        let tmp = path.with_extension(format!("part{}", std::process::id()));
        let file = crate::private_fs::create_file(&tmp)
            .map(tokio::fs::File::from_std)
            .map_err(|e| S3Error::BodyReadError(format!("local object {}: {e}", self.key)))?;
        self.tmp_path = Some(tmp);
        self.file = Some(file);
        Ok(())
    }

    /// Feed one chunk.
    ///
    /// # Errors
    ///
    /// When the chunk cannot be written.
    pub async fn write_chunk(&mut self, chunk: &[u8]) -> Result<(), S3Error> {
        use tokio::io::AsyncWriteExt as _;
        self.ensure_open()?;
        let Some(file) = self.file.as_mut() else {
            return Err(S3Error::BodyReadError(format!(
                "local object {}: upload not open",
                self.key
            )));
        };
        file.write_all(chunk)
            .await
            .map_err(|e| S3Error::BodyReadError(format!("local object {}: {e}", self.key)))?;
        self.total = self.total.saturating_add(u64::try_from(chunk.len()).unwrap_or(0));
        Ok(())
    }

    /// Finish the upload: flush, then rename onto the object.
    ///
    /// # Errors
    ///
    /// When the object cannot be completed.
    pub async fn finish(mut self) -> Result<u64, S3Error> {
        use tokio::io::AsyncWriteExt as _;
        self.ensure_open()?;
        if let Some(mut file) = self.file.take() {
            file.flush()
                .await
                .map_err(|e| S3Error::BodyReadError(format!("local object {}: {e}", self.key)))?;
        }
        let Some(tmp) = self.tmp_path.take() else {
            return Err(S3Error::BodyReadError(format!(
                "local object {}: upload not open",
                self.key
            )));
        };
        let path = self.store.object_path(&self.key)?;
        tokio::fs::rename(&tmp, &path)
            .await
            .map_err(|e| S3Error::BodyReadError(format!("local object {}: {e}", self.key)))?;
        Ok(self.total)
    }

    /// Abort the upload, removing the partial file.
    pub async fn abort(mut self) {
        self.file.take();
        if let Some(tmp) = self.tmp_path.take() {
            let _ = tokio::fs::remove_file(tmp).await;
        }
    }
}

#[cfg(test)]
mod local_store_tests {
    use super::*;

    /// P08.S03, BAK-016: a local store round-trips objects on disk: stream
    /// up, list, size, read back, delete.
    #[tokio::test]
    async fn a_local_store_round_trips_objects() {
        let dir = tempfile::tempdir().unwrap();
        let store = ObjectStore::Local(LocalStore::new(dir.path().to_path_buf()));
        let mut upload = store.start_stream_upload("backups/app/postgres/20261212_000000.dump");
        upload.write_chunk(b"PGDMP-one").await.unwrap();
        upload.write_chunk(b"-two").await.unwrap();
        assert_eq!(upload.finish().await.unwrap(), 13);
        store.put_object("backups/app/postgres/20261212_010000.key.txt", b"secret").await.unwrap();

        let listed = store.list_every_object_with_sizes("backups/app/postgres/").await.unwrap();
        assert_eq!(listed.len(), 2, "both objects listed: {listed:?}");
        assert_eq!(
            store.object_size("backups/app/postgres/20261212_000000.dump").await.unwrap(),
            Some(13)
        );
        let head = store.object_head("backups/app/postgres/20261212_000000.dump", 5).await.unwrap();
        assert_eq!(head.as_deref(), Some(&b"PGDMP"[..]));
        let body = store.get_object("backups/app/postgres/20261212_000000.dump").await.unwrap();
        assert_eq!(body, b"PGDMP-one-two");

        use tokio::io::AsyncReadExt as _;
        let mut streamed = Vec::new();
        store
            .get_object_stream("backups/app/postgres/20261212_010000.key.txt")
            .await
            .unwrap()
            .into_async_read()
            .read_to_end(&mut streamed)
            .await
            .unwrap();
        assert_eq!(streamed, b"secret");

        store.delete_object("backups/app/postgres/20261212_000000.dump").await.unwrap();
        assert_eq!(
            store.object_size("backups/app/postgres/20261212_000000.dump").await.unwrap(),
            None
        );
        // A traversal key never escapes the root.
        assert!(store.object_size("../escape.dump").await.unwrap().is_none());
    }
}
