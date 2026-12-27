#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::path::{Path, PathBuf};

use oxploy_test_support::{containers::shared_database_url, skip_without_database};
use sea_orm::{ConnectionTrait, Database, DatabaseBackend, DatabaseConnection, Statement};

use super::*;

const KEY: &str = "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff";

fn put(root: &Path, path: &str, text: &str) {
    let path = root.join(path);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

fn read(root: &Path, path: &str) -> String {
    std::fs::read_to_string(root.join(path)).unwrap()
}

fn data_dir(root: &Path) -> PathBuf {
    let data = root.join("data");
    put(&data, "traefik/acme.json", "certificates");
    put(&data, "OXPLOY_DATA_KEY", &format!("OXPLOY_DATA_KEY='{KEY}'\n"));
    put(&data, "notes/copy-of-key", KEY);
    put(&data, "monitoring/series", "metrics");
    put(&data, "local-backups/b/app/web-server/1.dump", "older archive");
    put(&data, "local-backups/b/app/postgres/1.dump", "a dump");
    #[cfg(unix)]
    std::os::unix::fs::symlink("traefik/acme.json", data.join("link")).unwrap();
    data
}

fn options(include_data_key: bool) -> ArchiveOptions {
    ArchiveOptions {
        panel_version: "1.0.0".to_owned(),
        data_key: Some(KEY.to_owned()),
        include_data_key,
        missing_database: None,
    }
}

fn archive_of(root: &Path, include_data_key: bool) -> PathBuf {
    let data = data_dir(root);
    let dump = root.join("database.dump");
    std::fs::write(&dump, "PGDMP the rows").unwrap();
    let out = root.join("archive.tar");
    let file = std::fs::File::create(&out).unwrap();
    write_archive(&data, Some(&dump), file, &options(include_data_key)).unwrap();
    out
}

fn contains(path: &Path, text: &str) -> bool {
    std::fs::read(path).unwrap().windows(text.len()).any(|window| window == text.as_bytes())
}

#[test]
fn the_archive_holds_the_dump_the_files_and_their_checksums_but_not_the_key() {
    let tmp = tempfile::tempdir().unwrap();
    let archive = archive_of(tmp.path(), false);
    assert!(!contains(&archive, KEY));

    let unpacked = unpack(&archive, &tmp.path().join("staging")).unwrap();
    let manifest = unpacked.manifest.unwrap();
    let listed: Vec<&str> = manifest.files.iter().map(|file| file.path.as_str()).collect();
    assert_eq!(listed, ["link", "local-backups/b/app/postgres/1.dump", "traefik/acme.json"]);
    assert_eq!(manifest.data_key_fingerprint, Some(key_fingerprint(KEY)));
    assert!(!manifest.includes_data_key);
    assert_eq!(unpacked.data_key, None);
    assert_eq!(read(&unpacked.files, "traefik/acme.json"), "certificates");
    assert_eq!(std::fs::read_to_string(unpacked.dump.unwrap()).unwrap(), "PGDMP the rows");
}

#[test]
fn the_key_is_in_the_archive_only_when_asked_for() {
    let tmp = tempfile::tempdir().unwrap();
    let archive = archive_of(tmp.path(), true);
    let unpacked = unpack(&archive, &tmp.path().join("staging")).unwrap();
    assert_eq!(unpacked.data_key.as_deref(), Some(KEY));
    assert!(unpacked.files.join(DATA_KEY_FILE).is_file());
}

fn refusal(archive: &Path, staging: &Path) -> String {
    unpack(archive, staging).unwrap_err().to_string()
}

#[test]
fn a_damaged_archive_is_refused() {
    let tmp = tempfile::tempdir().unwrap();
    let archive = archive_of(tmp.path(), false);
    let bytes = std::fs::read(&archive).unwrap();

    let cut = tmp.path().join("cut.tar");
    std::fs::write(&cut, &bytes[..bytes.len() / 1024 * 512]).unwrap();
    assert!(refusal(&cut, &tmp.path().join("s1")).contains("cut short"));

    let changed = tmp.path().join("changed.tar");
    let mut other = bytes;
    let at = other.windows(12).position(|window| window == b"certificates").unwrap();
    other[at] = b'C';
    std::fs::write(&changed, other).unwrap();
    assert!(refusal(&changed, &tmp.path().join("s2")).contains("checksum"));
}

#[test]
fn an_entry_that_leaves_the_tree_is_refused() {
    let tmp = tempfile::tempdir().unwrap();
    let archive = tmp.path().join("evil.tar");
    let mut tar = tar::Builder::new(std::fs::File::create(&archive).unwrap());
    let mut header = tar::Header::new_gnu();
    header.set_size(1);
    header.set_mode(0o644);
    header.as_old_mut().name[..7].copy_from_slice(b"../evil");
    header.set_cksum();
    tar.append(&header, &b"x"[..]).unwrap();
    tar.into_inner().unwrap();
    assert!(refusal(&archive, &tmp.path().join("staging")).contains("outside"));
    assert!(!tmp.path().join("evil").exists());
}

fn legacy_archive(root: &Path) -> PathBuf {
    let source = root.join("legacy");
    put(&source, "traefik/acme.json", "restored");
    put(&source, "oxploy.env", "DATABASE_URL=old-host\n");
    put(&source, ".setup-complete", "");
    let archive = root.join("legacy.tar");
    let mut tar = tar::Builder::new(std::fs::File::create(&archive).unwrap());
    tar.append_dir_all(".", &source).unwrap();
    tar.into_inner().unwrap();
    archive
}

#[test]
fn files_are_replaced_kept_and_can_be_put_back() {
    let tmp = tempfile::tempdir().unwrap();
    let archive = legacy_archive(tmp.path());
    let unpacked = unpack(&archive, &tmp.path().join("staging")).unwrap();
    assert!(unpacked.manifest.is_none());

    let target = tmp.path().join("target");
    put(&target, "traefik/acme.json", "current");
    put(&target, "oxploy.env", "DATABASE_URL=this-host\n");
    put(&target, "untouched", "stays");
    let kept = tmp.path().join("kept");
    let applied = apply_files(&unpacked.files, &target, &kept).unwrap();

    assert_eq!(read(&target, "traefik/acme.json"), "restored");
    assert_eq!(read(&kept, "traefik/acme.json"), "current");
    assert_eq!(read(&target, "oxploy.env"), "DATABASE_URL=this-host\n");
    assert_eq!(read(&target, "oxploy.env.from-backup"), "DATABASE_URL=old-host\n");
    assert_eq!(read(&target, "untouched"), "stays");
    assert!(!target.join(".setup-complete").exists());

    applied.undo().unwrap();
    assert_eq!(read(&target, "traefik/acme.json"), "current");
    assert!(!target.join("oxploy.env.from-backup").exists());
}

fn database_url(url: &str, name: &str) -> String {
    let at = url.rfind('/').unwrap();
    format!("{}/{name}", &url[..at])
}

async fn names_like(admin: &DatabaseConnection, name: &str) -> Vec<String> {
    admin
        .query_all(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            "SELECT datname FROM pg_database WHERE datname LIKE $1 ORDER BY datname",
            [format!("{name}%").into()],
        ))
        .await
        .unwrap()
        .iter()
        .map(|row| row.try_get("", "datname").unwrap())
        .collect()
}

async fn has_marker(url: &str) -> bool {
    let db = Database::connect(url).await.unwrap();
    let found = db.execute_unprepared("SELECT 1 FROM marker").await.is_ok();
    db.close().await.unwrap();
    found
}

struct Target {
    tmp: tempfile::TempDir,
    admin: DatabaseConnection,
    name: String,
    options: RestoreOptions,
}

async fn target(pg_restore: &str) -> Target {
    let tmp = tempfile::tempdir().unwrap();
    let server = shared_database_url().await;
    let admin = Database::connect(database_url(&server, "postgres")).await.unwrap();
    let name = format!("panel_{}", ulid::Ulid::new().to_string().to_lowercase());
    admin.execute_unprepared(&format!("CREATE DATABASE {name}")).await.unwrap();
    let url = database_url(&server, &name);
    let db = Database::connect(&url).await.unwrap();
    db.execute_unprepared("CREATE TABLE marker (id int)").await.unwrap();
    db.close().await.unwrap();

    let bin = tmp.path().join("bin");
    std::fs::create_dir(&bin).unwrap();
    std::os::unix::fs::symlink(pg_restore, bin.join("pg_restore")).unwrap();
    let archive = archive_of(tmp.path(), false);
    let data = tmp.path().join("new-host");
    put(&data, "traefik/acme.json", "fresh install");
    let options = RestoreOptions {
        archive,
        data_dir: data,
        database_url: url,
        data_key: Some(KEY.to_owned()),
        panel_version: "1.0.0".to_owned(),
        pg_bin_dir: Some(bin),
    };
    Target { tmp, admin, name, options }
}

async fn drop_all(target: &Target) {
    for name in names_like(&target.admin, &target.name).await {
        target
            .admin
            .execute_unprepared(&format!("DROP DATABASE {name} WITH (FORCE)"))
            .await
            .unwrap();
    }
}

fn assert_nothing_changed(target: &Target) {
    assert_eq!(read(&target.options.data_dir, "traefik/acme.json"), "fresh install");
    let entries = std::fs::read_dir(&target.options.data_dir).unwrap().count();
    assert_eq!(entries, 1, "no staging, kept or key file is left behind");
}

#[tokio::test]
async fn a_restore_swaps_the_database_and_keeps_what_it_replaced() {
    if skip_without_database().await {
        return;
    }
    let target = target("/bin/true").await;

    let report = restore_instance(&target.options).await.unwrap();

    let previous = report.previous_database.unwrap();
    assert!(report.database && report.key_written);
    assert_eq!(names_like(&target.admin, &target.name).await.len(), 2);
    let server = target.options.database_url.clone();
    assert!(has_marker(&database_url(&server, &previous)).await);
    assert!(!has_marker(&server).await);
    let data = &target.options.data_dir;
    assert_eq!(read(data, "traefik/acme.json"), "certificates");
    assert_eq!(read(&report.kept_files.unwrap(), "traefik/acme.json"), "fresh install");
    assert!(read(data, DATA_KEY_FILE).contains(KEY));
    drop_all(&target).await;
}

#[tokio::test]
async fn a_restore_is_refused_while_the_panel_is_connected() {
    if skip_without_database().await {
        return;
    }
    let target = target("/bin/true").await;
    let panel = Database::connect(&target.options.database_url).await.unwrap();

    let error = restore_instance(&target.options).await.unwrap_err().to_string();

    assert!(error.contains("stop the panel"), "{error}");
    assert_nothing_changed(&target);
    assert_eq!(names_like(&target.admin, &target.name).await, std::slice::from_ref(&target.name));
    panel.close().await.unwrap();
    drop_all(&target).await;
}

#[tokio::test]
async fn a_dump_that_cannot_be_read_back_changes_nothing() {
    if skip_without_database().await {
        return;
    }
    let target = target("/bin/false").await;

    let error = restore_instance(&target.options).await.unwrap_err().to_string();

    assert!(error.contains("pg_restore"), "{error}");
    assert_nothing_changed(&target);
    assert_eq!(names_like(&target.admin, &target.name).await, std::slice::from_ref(&target.name));
    assert!(has_marker(&target.options.database_url).await);
    drop_all(&target).await;
}

#[tokio::test]
async fn a_restore_without_the_data_key_is_refused() {
    if skip_without_database().await {
        return;
    }
    let mut target = target("/bin/true").await;
    target.options.data_key = None;

    let error = restore_instance(&target.options).await.unwrap_err().to_string();

    assert!(error.contains("OXPLOY_DATA_KEY"), "{error}");
    assert_nothing_changed(&target);
    assert!(target.tmp.path().join("archive.tar").is_file());
    drop_all(&target).await;
}

#[tokio::test]
async fn the_dump_is_what_pg_dump_writes_and_is_for_its_owner_alone() {
    use std::os::unix::fs::PermissionsExt as _;

    let tmp = tempfile::tempdir().unwrap();
    let url = "postgres://panel:secret@db.invalid:5432/oxploy";
    let out = tmp.path().join("database.dump");

    let database = PanelDatabase::detect(url, Some(PathBuf::from("/bin"))).await.unwrap();
    assert!(database.dump(&out).await.is_err(), "there is no pg_dump in /bin");

    let bin = tmp.path().join("bin");
    std::fs::create_dir(&bin).unwrap();
    let pg_dump = bin.join("pg_dump");
    std::fs::write(&pg_dump, "#!/bin/sh\nprintf 'PGDMP %s %s' \"$PGUSER\" \"$PGPASSWORD\"\n")
        .unwrap();
    std::fs::set_permissions(&pg_dump, std::fs::Permissions::from_mode(0o700)).unwrap();
    let database = PanelDatabase::detect(url, Some(bin)).await.unwrap();
    database.dump(&out).await.unwrap();

    assert_eq!(std::fs::read_to_string(&out).unwrap(), "PGDMP panel secret");
    assert_eq!(std::fs::metadata(&out).unwrap().permissions().mode() & 0o777, 0o600);
}

fn supplementary_group() -> u32 {
    let out = std::process::Command::new("id").arg("-G").output().unwrap().stdout;
    let own = std::fs::metadata(tempfile::tempdir().unwrap().path()).unwrap();
    String::from_utf8(out)
        .unwrap()
        .split_whitespace()
        .map(|id| id.parse().unwrap())
        .find(|id| *id != std::os::unix::fs::MetadataExt::gid(&own))
        .unwrap_or(65_534)
}

fn owner_and_mode(path: &Path) -> (u32, u32, u32) {
    use std::os::unix::fs::MetadataExt as _;
    let meta = std::fs::symlink_metadata(path).unwrap();
    (meta.uid(), meta.gid(), meta.mode() & 0o7777)
}

fn give(path: &Path, group: u32, mode: u32) {
    std::os::unix::fs::chown(path, None, Some(group)).unwrap();
    set_mode(path, mode).unwrap();
}

const OWNED: [(&str, u32); 4] = [
    ("compose/app", 0o2775),
    ("compose/app/tool", 0o4750),
    ("compose/app/shared", 0o1777),
    ("compose/app/sealed", 0o500),
];

fn owned_data(root: &Path, group: u32) -> PathBuf {
    let data = root.join("data");
    put(&data, "compose/app/tool", "tool");
    put(&data, "compose/app/shared/file", "shared");
    put(&data, "compose/app/sealed/file", "sealed");
    for (path, mode) in OWNED.iter().rev() {
        give(&data.join(path), group, *mode);
    }
    std::os::unix::fs::symlink("tool", data.join("compose/app/link")).unwrap();
    std::os::unix::fs::lchown(data.join("compose/app/link"), None, Some(group)).unwrap();
    data
}

fn unseal(root: &Path) {
    for dir in ["data", "target", "copy", "staging/data"] {
        let sealed = root.join(dir).join("compose/app/sealed");
        if sealed.is_dir() {
            set_mode(&sealed, 0o700).unwrap();
        }
    }
}

#[test]
fn a_restore_keeps_owners_and_every_mode_bit() {
    let tmp = tempfile::tempdir().unwrap();
    let group = supplementary_group();
    let data = owned_data(tmp.path(), group);
    let archive = tmp.path().join("archive.tar");
    let file = std::fs::File::create(&archive).unwrap();
    write_archive(&data, None, file, &options(false)).unwrap();
    let uid = owner_and_mode(&data).0;
    for entry in tar::Archive::new(std::fs::File::open(&archive).unwrap()).entries().unwrap() {
        let entry = entry.unwrap();
        let path = entry.path().unwrap().into_owned();
        if OWNED.iter().any(|(owned, _)| path == Path::new("data").join(owned)) {
            let header = entry.header();
            assert_eq!(header.uid().unwrap(), u64::from(uid));
            assert_eq!(header.gid().unwrap(), u64::from(group));
        }
    }

    let target = tmp.path().join("target");
    put(&target, "compose/app/kept", "stays");
    set_mode(&target.join("compose/app"), 0o700).unwrap();
    let before = owner_and_mode(&target.join("compose/app"));
    let unpacked = unpack(&archive, &tmp.path().join("staging")).unwrap();
    let applied = apply_files(&unpacked.files, &target, &tmp.path().join("kept")).unwrap();
    for (path, mode) in OWNED {
        assert_eq!(owner_and_mode(&target.join(path)), (uid, group, mode), "{path}");
    }
    assert_eq!(owner_and_mode(&target.join("compose/app/link")).1, group);

    let copy = tmp.path().join("copy");
    apply::copy_tree(&target, &copy).unwrap();
    for (path, mode) in OWNED {
        assert_eq!(owner_and_mode(&copy.join(path)), (uid, group, mode), "copied {path}");
    }
    assert_eq!(owner_and_mode(&copy.join("compose/app/link")).1, group);

    set_mode(&target.join("compose/app/sealed"), 0o700).unwrap();
    applied.undo().unwrap();
    assert_eq!(owner_and_mode(&target.join("compose/app")), before);
    assert!(!target.join("compose/app/tool").exists());
    unseal(tmp.path());
}

#[test]
fn a_restore_that_may_not_change_owners_goes_on() {
    let tmp = tempfile::tempdir().unwrap();
    let archive = tmp.path().join("old.tar");
    let mut tar = tar::Builder::new(std::fs::File::create(&archive).unwrap());
    let mut header = tar::Header::new_gnu();
    header.set_size(1);
    header.set_mode(0o1644);
    header.set_uid(54321);
    header.set_gid(54321);
    tar.append_data(&mut header, "./of-another", &b"x"[..]).unwrap();
    tar.into_inner().unwrap();

    let unpacked = unpack(&archive, &tmp.path().join("staging")).unwrap();
    let target = tmp.path().join("target");
    apply_files(&unpacked.files, &target, &tmp.path().join("kept")).unwrap();

    assert_eq!(read(&target, "of-another"), "x");
    assert_eq!(owner_and_mode(&target.join("of-another")).2, 0o1644);
}

#[test]
fn names_that_are_not_utf8_are_archived_and_special_files_are_left_out() {
    use std::os::unix::ffi::OsStrExt as _;

    let tmp = tempfile::tempdir().unwrap();
    let data = tmp.path().join("data");
    let dir = std::ffi::OsStr::from_bytes(b"caf\xe9");
    let file = std::ffi::OsStr::from_bytes(b"\xff.txt");
    std::fs::create_dir_all(data.join(dir)).unwrap();
    std::fs::write(data.join(dir).join(file), "bytes").unwrap();
    let _socket = std::os::unix::net::UnixListener::bind(data.join("socket")).unwrap();

    let archive = tmp.path().join("archive.tar");
    let out = std::fs::File::create(&archive).unwrap();
    let manifest = write_archive(&data, None, out, &options(false)).unwrap();
    assert_eq!(manifest.files.len(), 1);
    assert!(manifest.warnings.iter().any(|warning| warning.starts_with("socket ")));

    let unpacked = unpack(&archive, &tmp.path().join("staging")).unwrap();
    let target = tmp.path().join("target");
    apply_files(&unpacked.files, &target, &tmp.path().join("kept")).unwrap();
    assert_eq!(std::fs::read_to_string(target.join(dir).join(file)).unwrap(), "bytes");
}

#[tokio::test]
async fn an_archive_without_a_dump_restores_the_files_alone() {
    if skip_without_database().await {
        return;
    }
    let mut target = target("/bin/false").await;
    let data = target.tmp.path().join("data");
    let out = std::fs::File::create(&target.options.archive).unwrap();
    let mut without = options(false);
    without.missing_database = Some("no pg_dump".to_owned());
    let manifest = write_archive(&data, None, out, &without).unwrap();
    assert!(manifest.database.is_none());
    assert_eq!(manifest.warnings, ["the database is not in this backup: no pg_dump"]);
    target.options.data_key = None;

    let report = restore_instance(&target.options).await.unwrap();

    assert!(!report.database && !report.key_written);
    assert_eq!(report.previous_database, None);
    assert!(has_marker(&target.options.database_url).await);
    assert_eq!(read(&target.options.data_dir, "traefik/acme.json"), "certificates");
    drop_all(&target).await;
}

#[tokio::test]
async fn only_a_missing_or_older_pg_dump_is_no_dump_tool() {
    use std::os::unix::fs::PermissionsExt as _;

    let tmp = tempfile::tempdir().unwrap();
    let url = "postgres://panel:secret@db.invalid:5432/oxploy";
    let out = tmp.path().join("database.dump");
    let database = PanelDatabase::detect(url, Some(tmp.path().to_path_buf())).await.unwrap();
    let dumped = |error: &str| {
        let pg_dump = tmp.path().join("pg_dump");
        std::fs::write(&pg_dump, format!("#!/bin/sh\necho '{error}' >&2\nexit 1\n")).unwrap();
        std::fs::set_permissions(&pg_dump, std::fs::Permissions::from_mode(0o700)).unwrap();
    };

    let missing = database.dump(&out).await.unwrap_err();
    assert!(matches!(missing, InstanceBackupError::NoDumpTool(_)), "{missing}");
    dumped("pg_dump: error: aborting because of server version mismatch");
    let older = database.dump(&out).await.unwrap_err();
    assert!(matches!(older, InstanceBackupError::NoDumpTool(_)), "{older}");
    dumped("pg_dump: error: password authentication failed");
    let refused = database.dump(&out).await.unwrap_err();
    assert!(matches!(refused, InstanceBackupError::Refused(_)), "{refused}");
}
