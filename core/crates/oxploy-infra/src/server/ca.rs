//! The internal CA of a server (DNS-009, P09.S10): a certificate authority
//! per server, with its key encrypted at rest, and the certificates it issues.
//!
//! The CA signs the certificates Oxploy gives to the services of a server that
//! speak TLS, as the databases of P07.S03 will: a client that trusts the CA of
//! the server checks each of them (`sslmode=verify-full`) with nothing
//! installed there beyond the CA it downloads. The CA is made on demand
//! ([`ensure`]), and [`rotate`] replaces it by a new one and issues every
//! certificate the previous one signed again, so that a client which takes the
//! new CA is answered by every service again once each reads its new
//! certificate.
//!
//! A CA is valid for ten years and a certificate it issues for a year. Each
//! has a key of its own, on P-256, which the TLS stacks of these services
//! read, and is signed with SHA-256. The key of every row is stored
//! `enc:`-encrypted under `OXPLOY_DATA_KEY`; where no key is configured
//! nothing is written, since a CA key in the clear would let anyone who reads
//! the database issue certificates the clients trust.
//!
//! Modelled on Coolify's `SslHelper` and `RegenerateSslCertJob`.

use std::fmt;
use std::net::IpAddr;
use std::str::FromStr;

use chrono::Datelike;
use rcgen::{
    BasicConstraints, CertificateParams, DistinguishedName, DnType, ExtendedKeyUsagePurpose, IsCa,
    Issuer, KeyPair, KeyUsagePurpose,
};
use sea_orm::entity::prelude::TimeDateTimeWithTimeZone;
use sea_orm::{
    ActiveModelTrait, ColumnTrait, DatabaseConnection, EntityTrait, QueryFilter, QueryOrder, Set,
    TransactionTrait,
};
use tracing::instrument;

use crate::db::entities::server_certificate;
use crate::db::services::core::generate_id;
use crate::error::InfraError;

/// The common name of the CA of every server.
pub const CA_COMMON_NAME: &str = "Oxploy CA Certificate";

/// The `server_id` the CA of the local host is kept under (P07.S03).
///
/// The local host has no row in `server`, but its databases speak TLS like a remote server's
/// do, so their certificates are issued by a CA of their own, kept under this id in
/// `server_certificate`, which no remote server row takes.
pub const LOCAL_SERVER_ID: &str = "local";

/// The `server_id` a service's CA is looked up under: the local host's own id where the
/// service is on no remote server, and its server's id where it is.
#[must_use]
pub fn ca_server_id(server_id: Option<&str>) -> String {
    match server_id.map(str::trim).filter(|id| !id.is_empty()) {
        Some(id) if id != LOCAL_SERVER_ID => id.to_owned(),
        _ => LOCAL_SERVER_ID.to_owned(),
    }
}

/// How many days the CA of a server is valid.
const CA_VALID_DAYS: i64 = 10 * 365;

/// How many days a certificate the CA issues is valid.
pub const ISSUED_VALID_DAYS: i64 = 365;

/// The organization every certificate names.
const ORGANIZATION: &str = "Oxploy";

/// Prefix of a key stored encrypted.
const ENC_PREFIX: &str = "enc:";

/// What a function that stores a key answers where none is configured.
const NO_KEY: &str =
    "OXPLOY_DATA_KEY is not set; the key of a certificate is not stored unencrypted";

/// A certificate and the key that goes with it, in PEM.
///
/// Its `Debug` leaves the key out.
#[derive(Clone, PartialEq, Eq)]
pub struct Pair {
    /// The certificate, in PEM.
    pub certificate: String,
    /// The key of the certificate, in PEM.
    pub private_key: String,
}

impl fmt::Debug for Pair {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Pair")
            .field("certificate", &self.certificate)
            .field("private_key", &"[elided]")
            .finish()
    }
}

/// What a certificate is issued for.
#[derive(Debug, Clone, Copy)]
pub struct Subject<'a> {
    /// The kind of the resource, as the part of Oxploy that asks names it:
    /// `database`.
    pub kind: &'a str,
    /// The id of the resource.
    pub id: &'a str,
    /// The common name of the certificate: the first name it answers to, a
    /// hostname or an address.
    pub common_name: &'a str,
    /// The other names the certificate answers to: hostnames and addresses.
    pub names: &'a [String],
}

/// A certificate just made, and what its row keeps of it besides its key.
struct Sealed {
    pair: Pair,
    /// Unix seconds of the end of its validity.
    valid_until: i64,
    /// The names it answers to, its common name first.
    names: Vec<String>,
}

/// What rotating the CA of a server came to.
#[derive(Debug)]
pub struct Rotation {
    /// The new CA.
    pub ca: server_certificate::Model,
    /// The certificates the previous CA had issued, issued again by the new
    /// one: the same names, a new key and a new signature each.
    pub reissued: Vec<server_certificate::Model>,
}

/// What went wrong with the CA of a server.
#[derive(Debug, thiserror::Error)]
pub enum CaError {
    /// The database could not be asked.
    #[error("database error: {0}")]
    Database(#[from] sea_orm::DbErr),
    /// A certificate could not be made, or a key neither stored nor read.
    #[error(transparent)]
    Infra(Box<InfraError>),
    /// The server has no CA certificate.
    #[error("the server has no CA certificate")]
    NoCa,
}

impl From<InfraError> for CaError {
    fn from(err: InfraError) -> Self {
        Self::Infra(Box::new(err))
    }
}

/// Make a new CA: a key on P-256, and the certificate signed with it: `CA:TRUE`
/// with a path length of zero, allowed to sign certificates and revocation
/// lists only, valid for ten years.
///
/// # Errors
///
/// [`InfraError`] where the key cannot be generated or the certificate signed.
pub fn generate_ca() -> Result<Pair, InfraError> {
    make_ca().map(|made| made.pair)
}

/// Issue a certificate signed by `ca`, for `common_name` and each of `names`.
///
/// It is valid for a year, allowed to authenticate a server and a client and
/// never to sign. Each name is a hostname or an address, and the certificate
/// answers to the common name whether `names` repeats it or not.
///
/// # Errors
///
/// [`InfraError`] where a name is neither a hostname nor an address, the key
/// of `ca` cannot be read, or the certificate cannot be signed.
pub fn issue(ca: &Pair, common_name: &str, names: &[String]) -> Result<Pair, InfraError> {
    make_issued(ca, common_name, names).map(|made| made.pair)
}

/// The CA of `server_id` as its row keeps it, where there is one.
///
/// # Errors
///
/// [`sea_orm::DbErr`] when the database cannot be asked.
#[instrument(skip_all, fields(server_id = %server_id))]
pub async fn find_ca(
    db: &DatabaseConnection,
    server_id: &str,
) -> Result<Option<server_certificate::Model>, sea_orm::DbErr> {
    server_certificate::Entity::find()
        .filter(server_certificate::Column::ServerId.eq(server_id))
        .filter(server_certificate::Column::IsCa.eq(true))
        .one(db)
        .await
}

/// The certificates the CA of `server_id` issued, by common name.
///
/// # Errors
///
/// [`sea_orm::DbErr`] when the database cannot be asked.
#[instrument(skip_all, fields(server_id = %server_id))]
pub async fn issued(
    db: &DatabaseConnection,
    server_id: &str,
) -> Result<Vec<server_certificate::Model>, sea_orm::DbErr> {
    server_certificate::Entity::find()
        .filter(server_certificate::Column::ServerId.eq(server_id))
        .filter(server_certificate::Column::IsCa.eq(false))
        .order_by_asc(server_certificate::Column::CommonName)
        .all(db)
        .await
}

/// The certificate the CA of `server_id` issued for the resource `kind`
/// names by `resource_id`, where there is one.
///
/// # Errors
///
/// [`sea_orm::DbErr`] when the database cannot be asked.
#[instrument(skip_all, fields(server_id = %server_id, kind = kind, resource_id = resource_id))]
pub async fn find_issued(
    db: &DatabaseConnection,
    server_id: &str,
    kind: &str,
    resource_id: &str,
) -> Result<Option<server_certificate::Model>, sea_orm::DbErr> {
    server_certificate::Entity::find()
        .filter(server_certificate::Column::ServerId.eq(server_id))
        .filter(server_certificate::Column::ResourceKind.eq(kind))
        .filter(server_certificate::Column::ResourceId.eq(resource_id))
        .one(db)
        .await
}

/// The CA of `server_id`: the one it has, or a new one, stored with its key
/// encrypted under `key`. Of two requests that find none at once, both end
/// with the one the unique index let in.
///
/// # Errors
///
/// [`CaError::Infra`] where `key` is `None` or the CA cannot be made;
/// [`CaError::Database`] where it cannot be stored.
#[instrument(skip_all, fields(server_id = %server_id))]
pub async fn ensure(
    db: &DatabaseConnection,
    server_id: &str,
    key: Option<&[u8]>,
) -> Result<server_certificate::Model, CaError> {
    if let Some(ca) = find_ca(db, server_id).await? {
        return Ok(ca);
    }
    let key = stored_key(key)?;
    let made = make_ca()?;
    let mut row = server_certificate::ActiveModel {
        id: Set(generate_id()),
        server_id: Set(server_id.to_owned()),
        is_ca: Set(true),
        resource_kind: Set(None),
        resource_id: Set(None),
        common_name: Set(CA_COMMON_NAME.to_owned()),
        subject_alternative_names: Set(serde_json::json!([])),
        ..Default::default()
    };
    carry(&mut row, &made, key)?;
    match row.insert(db).await {
        Ok(inserted) => Ok(inserted),
        Err(e) => {
            if let Some(ca) = find_ca(db, server_id).await? {
                return Ok(ca);
            }
            Err(e.into())
        }
    }
}

/// Issue a certificate for `subject`, signed by the CA of `server_id`, and
/// keep it in the place of the one that resource has, where it has one.
///
/// The CA is made first where the server has none.
///
/// # Errors
///
/// [`CaError::Infra`] where `key` is `None`, `subject` names no resource or a
/// name is not one a certificate can answer to; [`CaError::Database`] where
/// the certificate cannot be stored.
#[instrument(skip_all, fields(server_id = %server_id, kind = subject.kind, resource_id = subject.id))]
pub async fn issue_for(
    db: &DatabaseConnection,
    server_id: &str,
    subject: &Subject<'_>,
    key: Option<&[u8]>,
) -> Result<server_certificate::Model, CaError> {
    if subject.kind.trim().is_empty() || subject.id.trim().is_empty() {
        return Err(InfraError::OperationFailed(
            "a certificate is issued for a resource, named by its kind and its id".to_owned(),
        )
        .into());
    }
    let key = stored_key(key)?;
    let ca = ensure(db, server_id, Some(key)).await?;
    let made = make_issued(&pair_of(&ca, Some(key))?, subject.common_name, subject.names)?;
    let names = Set(serde_json::json!(made.names));

    let Some(previous) = find_issued(db, server_id, subject.kind, subject.id).await? else {
        let mut row = server_certificate::ActiveModel {
            id: Set(generate_id()),
            server_id: Set(server_id.to_owned()),
            is_ca: Set(false),
            resource_kind: Set(Some(subject.kind.to_owned())),
            resource_id: Set(Some(subject.id.to_owned())),
            common_name: Set(subject.common_name.to_owned()),
            subject_alternative_names: names,
            ..Default::default()
        };
        carry(&mut row, &made, key)?;
        return row.insert(db).await.map_err(Into::into);
    };
    let mut row: server_certificate::ActiveModel = previous.into();
    row.common_name = Set(subject.common_name.to_owned());
    row.subject_alternative_names = names;
    carry(&mut row, &made, key)?;
    row.update(db).await.map_err(Into::into)
}

/// Replace the CA of `server_id` by a new one, with a new key of its own.
///
/// Every certificate the previous CA had signed is issued again, for the
/// names each answers to. All of it is written in one transaction, or nothing
/// is.
///
/// Nothing is written to the server: the part of Oxploy that puts a
/// certificate where its service reads it writes the new one in its turn.
///
/// # Errors
///
/// [`CaError::NoCa`] where the server has no CA to rotate; [`CaError::Infra`]
/// where `key` is `None` or a certificate cannot be made or read;
/// [`CaError::Database`] where the rows cannot be written.
#[instrument(skip_all, fields(server_id = %server_id))]
pub async fn rotate(
    db: &DatabaseConnection,
    server_id: &str,
    key: Option<&[u8]>,
) -> Result<Rotation, CaError> {
    let previous = find_ca(db, server_id).await?.ok_or(CaError::NoCa)?;
    let key = stored_key(key)?;
    let made = make_ca()?;
    let mut remade = Vec::new();
    for leaf in issued(db, server_id).await? {
        let names = names_of(&leaf)?;
        let again = make_issued(&made.pair, &leaf.common_name, &names)?;
        remade.push((leaf, again));
    }

    let tx = db.begin().await?;
    let mut row: server_certificate::ActiveModel = previous.into();
    carry(&mut row, &made, key)?;
    let ca = row.update(&tx).await?;
    let mut reissued = Vec::with_capacity(remade.len());
    for (leaf, again) in remade {
        let mut row: server_certificate::ActiveModel = leaf.into();
        carry(&mut row, &again, key)?;
        reissued.push(row.update(&tx).await?);
    }
    tx.commit().await?;
    Ok(Rotation { ca, reissued })
}

/// The certificate and the key of `row`, the key read under `key`.
///
/// # Errors
///
/// [`InfraError`] where `key` is `None`, the key of the row is not stored
/// encrypted, or it cannot be read.
pub fn pair_of(row: &server_certificate::Model, key: Option<&[u8]>) -> Result<Pair, InfraError> {
    Ok(Pair { certificate: row.certificate.clone(), private_key: open(key, &row.private_key)? })
}

/// The names a certificate of the CA answers to: its common name first.
///
/// # Errors
///
/// [`InfraError`] where the row does not keep them as a list of names.
pub fn names_of(row: &server_certificate::Model) -> Result<Vec<String>, InfraError> {
    serde_json::from_value(row.subject_alternative_names.clone()).map_err(|e| {
        InfraError::OperationFailed(format!(
            "the names of the certificate {} cannot be read: {e}",
            row.id
        ))
    })
}

/// Set `made` on `row`: its certificate, its key encrypted under `key`, when
/// it stops being valid and when it was issued. What `row` else names, it
/// keeps.
fn carry(
    row: &mut server_certificate::ActiveModel,
    made: &Sealed,
    key: &[u8],
) -> Result<(), InfraError> {
    row.certificate = Set(made.pair.certificate.clone());
    row.private_key = Set(seal(key, &made.pair.private_key)?);
    row.valid_until = Set(instant(made.valid_until)?);
    row.created_at = Set(TimeDateTimeWithTimeZone::now_utc());
    Ok(())
}

/// The key to store under, where one is configured.
fn stored_key(key: Option<&[u8]>) -> Result<&[u8], InfraError> {
    key.ok_or_else(|| InfraError::OperationFailed(NO_KEY.to_owned()))
}

/// Store `secret` under `key`, as `enc:` and its ciphertext.
fn seal(key: &[u8], secret: &str) -> Result<String, InfraError> {
    let ciphertext = oxploy_auth::encrypt(key, secret).map_err(|e| {
        InfraError::OperationFailed(format!("the key of a certificate could not be encrypted: {e}"))
    })?;
    Ok(format!("{ENC_PREFIX}{ciphertext}"))
}

/// Read a key stored encrypted under `key`.
fn open(key: Option<&[u8]>, stored: &str) -> Result<String, InfraError> {
    let ciphertext = stored.strip_prefix(ENC_PREFIX).ok_or_else(|| {
        InfraError::OperationFailed("the key of a certificate is not stored encrypted".to_owned())
    })?;
    let key = key.ok_or_else(|| {
        InfraError::OperationFailed(
            "OXPLOY_DATA_KEY is not set; the key of a certificate cannot be read".to_owned(),
        )
    })?;
    oxploy_auth::decrypt(key, ciphertext).map_err(|e| {
        InfraError::OperationFailed(format!("the key of a certificate could not be read: {e}"))
    })
}

/// A new CA.
fn make_ca() -> Result<Sealed, InfraError> {
    let key = KeyPair::generate().map_err(making("the CA could not be made"))?;
    let mut params = ca_params();
    valid_for(&mut params, CA_VALID_DAYS)?;
    let certificate = params.self_signed(&key).map_err(making("the CA could not be signed"))?.pem();
    Ok(sealed(certificate, &key, &params, Vec::new()))
}

/// A certificate for `common_name` and `names`, signed by `ca`.
fn make_issued(ca: &Pair, common_name: &str, names: &[String]) -> Result<Sealed, InfraError> {
    let ca_key = KeyPair::from_pem(&ca.private_key).map_err(|e| {
        InfraError::OperationFailed(format!("the key of the CA could not be read: {e}"))
    })?;
    let issuer = Issuer::new(ca_params(), ca_key);
    let (mut params, names) = issued_params(common_name, names)?;
    valid_for(&mut params, ISSUED_VALID_DAYS)?;
    let key = KeyPair::generate().map_err(making("a certificate could not be made"))?;
    let certificate = params
        .signed_by(&key, &issuer)
        .map_err(making("a certificate could not be signed by the CA"))?
        .pem();
    Ok(sealed(certificate, &key, &params, names))
}

/// The parameters of the CA: its name and what it may do, as [`Issuer`] reads
/// them to sign with a CA it did not make in this call.
fn ca_params() -> CertificateParams {
    let mut params = CertificateParams::default();
    params.distinguished_name = name_of(CA_COMMON_NAME);
    params.is_ca = IsCa::Ca(BasicConstraints::Constrained(0));
    params.key_usages = vec![KeyUsagePurpose::KeyCertSign, KeyUsagePurpose::CrlSign];
    params.use_authority_key_identifier_extension = true;
    params
}

/// The parameters of a certificate for `common_name` and `names`, and the
/// names it answers to: both, the common name first and once. It is no CA.
fn issued_params(
    common_name: &str,
    names: &[String],
) -> Result<(CertificateParams, Vec<String>), InfraError> {
    let mut all = vec![checked(common_name)?];
    for name in names {
        let name = checked(name)?;
        if !all.contains(&name) {
            all.push(name);
        }
    }
    let mut params = CertificateParams::new(all.clone())
        .map_err(making("the names of a certificate could not be written"))?;
    params.distinguished_name = name_of(common_name);
    params.is_ca = IsCa::ExplicitNoCa;
    params.key_usages = vec![KeyUsagePurpose::DigitalSignature, KeyUsagePurpose::KeyAgreement];
    params.extended_key_usages =
        vec![ExtendedKeyUsagePurpose::ServerAuth, ExtendedKeyUsagePurpose::ClientAuth];
    params.use_authority_key_identifier_extension = true;
    Ok((params, all))
}

/// `name` as it goes into a certificate: an address, or a hostname.
fn checked(name: &str) -> Result<String, InfraError> {
    if IpAddr::from_str(name).is_ok() {
        return Ok(name.to_owned());
    }
    oxploy_domain::validate::validate_hostname(name).map_err(|e| {
        InfraError::OperationFailed(format!(
            "`{name}` is not a name a certificate can answer to: {e}"
        ))
    })?;
    Ok(name.to_owned())
}

/// The name of a certificate: the organization, then its common name.
fn name_of(common_name: &str) -> DistinguishedName {
    let mut name = DistinguishedName::new();
    name.push(DnType::OrganizationName, ORGANIZATION);
    name.push(DnType::CommonName, common_name);
    name
}

/// Make `params` valid from today for `days`, in whole days.
fn valid_for(params: &mut CertificateParams, days: i64) -> Result<(), InfraError> {
    let today = chrono::Utc::now().date_naive();
    let days = chrono::TimeDelta::try_days(days).ok_or_else(out_of_range)?;
    let last = today.checked_add_signed(days).ok_or_else(out_of_range)?;
    let (year, month, day) = parts(today)?;
    params.not_before = rcgen::date_time_ymd(year, month, day);
    let (year, month, day) = parts(last)?;
    params.not_after = rcgen::date_time_ymd(year, month, day);
    Ok(())
}

/// The calendar parts of `date`, as [`rcgen::date_time_ymd`] takes them.
fn parts(date: chrono::NaiveDate) -> Result<(i32, u8, u8), InfraError> {
    let month = u8::try_from(date.month()).map_err(|_| out_of_range())?;
    let day = u8::try_from(date.day()).map_err(|_| out_of_range())?;
    Ok((date.year(), month, day))
}

fn out_of_range() -> InfraError {
    InfraError::OperationFailed("the days a certificate is valid for are out of range".to_owned())
}

/// `certificate` and `key` with what their `params` say of them.
fn sealed(
    certificate: String,
    key: &KeyPair,
    params: &CertificateParams,
    names: Vec<String>,
) -> Sealed {
    Sealed {
        pair: Pair { certificate, private_key: key.serialize_pem() },
        valid_until: params.not_after.unix_timestamp(),
        names,
    }
}

/// The instant of the Unix seconds `secs`.
fn instant(secs: i64) -> Result<TimeDateTimeWithTimeZone, InfraError> {
    TimeDateTimeWithTimeZone::from_unix_timestamp(secs).map_err(|e| {
        InfraError::OperationFailed(format!(
            "the end of the validity of a certificate is no date: {e}"
        ))
    })
}

/// The error of a certificate that could not be made, saying what was being done.
fn making(what: &'static str) -> impl Fn(rcgen::Error) -> InfraError {
    move |e| InfraError::OperationFailed(format!("{what}: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn openssl_verify(ca_pem: &str, leaf_pem: &str) -> bool {
        let dir = std::env::temp_dir().join(format!("oxploy-ca-test-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let ca = dir.join("ca.pem");
        let leaf = dir.join("leaf.pem");
        std::fs::write(&ca, ca_pem).unwrap();
        std::fs::write(&leaf, leaf_pem).unwrap();
        let out = std::process::Command::new("openssl")
            .args(["verify", "-CAfile"])
            .arg(&ca)
            .arg(&leaf)
            .output()
            .unwrap();
        String::from_utf8_lossy(&out.stdout).contains(": OK")
    }

    #[test]
    fn internal_ca_issued_certificate_verifies_against_its_ca() {
        let ca = generate_ca().unwrap();
        let names = vec!["db.internal".to_owned()];
        let leaf = issue(&ca, "db.internal", &names).unwrap();
        assert!(openssl_verify(&ca.certificate, &leaf.certificate));
        let other = generate_ca().unwrap();
        assert!(!openssl_verify(&other.certificate, &leaf.certificate));
    }

    #[test]
    fn internal_ca_stores_nothing_without_a_data_key() {
        assert!(stored_key(None).is_err());
    }

    #[tokio::test]
    async fn internal_ca_rotate_reissues_every_certificate_under_the_new_ca() {
        if oxploy_test_support::skip_without_database().await {
            return;
        }
        let db = oxploy_test_support::db::create_test_db_core().await;
        let user = crate::db::services::auth::create_user(&db, "ca-owner@example.com".into(), true)
            .await
            .unwrap();
        let org = crate::db::services::core::create_organization(&db, "CA Org".into(), user.id)
            .await
            .unwrap();
        let server = crate::db::services::core::create_server(
            &db,
            "ca-server".into(),
            "203.0.113.7".into(),
            22,
            "root".into(),
            "ca-server".into(),
            org.id,
        )
        .await
        .unwrap();
        let key = b"0123456789abcdef0123456789abcdef";
        let ca_row = ensure(&db, &server.server_id, Some(key)).await.unwrap();
        assert!(ca_row.private_key.starts_with("enc:"));
        let old_ca = pair_of(&ca_row, Some(key)).unwrap();
        let subject = Subject {
            kind: "database",
            id: "db-1",
            common_name: "db.internal",
            names: &["db.internal".to_owned()],
        };
        let leaf_row = issue_for(&db, &server.server_id, &subject, Some(key)).await.unwrap();
        let old_leaf = pair_of(&leaf_row, Some(key)).unwrap();
        assert!(openssl_verify(&old_ca.certificate, &old_leaf.certificate));

        let rotation = rotate(&db, &server.server_id, Some(key)).await.unwrap();
        assert_eq!(rotation.reissued.len(), 1);
        let new_ca_pair = pair_of(&rotation.ca, Some(key)).unwrap();
        let new_leaf = pair_of(&rotation.reissued[0], Some(key)).unwrap();
        assert!(openssl_verify(&new_ca_pair.certificate, &new_leaf.certificate));
        assert!(!openssl_verify(&old_ca.certificate, &new_leaf.certificate));
        assert!(rotation.reissued[0].private_key.starts_with("enc:"));
    }
}
