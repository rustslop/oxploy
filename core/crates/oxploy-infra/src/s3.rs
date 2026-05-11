//! S3 object storage stub.
//!
//! Provides a placeholder `S3Service` that returns errors for all operations.
//! Will be replaced with a proper implementation using `aws-sdk-s3` or raw
//! HTTP calls signed with AWS SigV4 when S3 integration is needed.

use thiserror::Error;

/// Errors produced by S3 operations.
#[derive(Debug, Error)]
pub enum S3Error {
    /// S3 is not yet implemented.
    #[error("S3 storage is not yet implemented")]
    NotImplemented,
}

/// Stub S3 service.
///
/// All methods return [`S3Error::NotImplemented`].
#[derive(Debug, Clone)]
pub struct S3Service {
    _bucket: String,
    _region: String,
}

impl S3Service {
    /// Create a new S3 service stub.
    #[allow(clippy::needless_pass_by_value)]
    pub fn new(bucket: String, region: String) -> Self {
        Self { _bucket: bucket, _region: region }
    }
}

#[allow(clippy::needless_pass_by_value)]
fn not_implemented<T>() -> Result<T, S3Error> {
    Err(S3Error::NotImplemented)
}

impl S3Service {
    /// Upload a file to S3.
    pub async fn put_object(&self, _key: &str, _data: &[u8]) -> Result<(), S3Error> {
        not_implemented()
    }

    /// Download a file from S3.
    pub async fn get_object(&self, _key: &str) -> Result<Vec<u8>, S3Error> {
        not_implemented()
    }

    /// Delete an object from S3.
    pub async fn delete_object(&self, _key: &str) -> Result<(), S3Error> {
        not_implemented()
    }

    /// Check if an object exists in S3.
    pub async fn object_exists(&self, _key: &str) -> Result<bool, S3Error> {
        not_implemented()
    }
}
