//! Post-deploy developer checks (P22.S04): the vulnerability scan of the
//! deployed image and the deployment screenshot.
//!
//! The scanner is Trivy, recorded here as the choice P22.S04 asks for: it
//! runs as a one-off container with the server docker socket mounted, so
//! it scans the image the server just built or pulled, and its JSON report
//! is read into counts and findings by the domain parser. A screenshot is
//! taken by a headless browser container writing a PNG at the deployed
//! address, returned base64 on its stdout and stored under the data
//! directory.
//!
//! Both are best-effort after a deploy: a failed scan or screenshot is
//! recorded on its own row and logged, and never fails the deploy that
//! already succeeded.

use std::path::Path;

use base64::Engine;
use oxploy_domain::devtools::summarize_trivy_report;
use oxploy_infra::db::entities::{deployment_screenshot, image_scan};
use oxploy_infra::server::ServerContext;
use sea_orm::{
    ActiveModelTrait, ColumnTrait, DatabaseConnection, EntityTrait, IntoActiveModel, QueryFilter,
    QueryOrder, Set,
};
use tracing::warn;

/// The scanner image (P22.S04 records the choice: Trivy).
pub const SCANNER_IMAGE: &str = "aquasec/trivy:latest";
/// The headless browser image used for the screenshot.
pub const SCREENSHOT_IMAGE: &str = "ghcr.io/puppeteer/puppeteer:latest";

/// The Trivy arguments for one image. The docker socket bind lets Trivy
/// read the image from the server daemon it was deployed on, including
/// images built locally that no registry holds.
#[must_use]
pub fn scanner_argv(image: &str) -> Vec<String> {
    vec![
        "trivy".to_owned(),
        "image".to_owned(),
        "--format".to_owned(),
        "json".to_owned(),
        "--scanners".to_owned(),
        "vuln".to_owned(),
        image.to_owned(),
    ]
}

/// The binds one scan runs with.
#[must_use]
pub fn scanner_binds() -> Vec<String> {
    vec![
        "/var/run/docker.sock:/var/run/docker.sock".to_owned(),
        // Keep Trivy's vulnerability database across scans instead of writing
        // a fresh ~2 GB copy into every scanner container's writable layer.
        "oxploy-trivy-cache:/root/.cache/trivy".to_owned(),
    ]
}

/// The headless-browser shell line for one screenshot. The browser binary
/// is whichever the image provides; $1 is the address, passed as an
/// argument.
const SCREENSHOT_SCRIPT: &str = "const p=require('puppeteer');(async()=>{const b=await p.launch({args:['--no-sandbox','--disable-gpu']});const page=await b.newPage();await page.setViewport({width:1280,height:800});await page.goto(process.argv[process.argv.length-1],{waitUntil:'load',timeout:20000});const buf=await page.screenshot({type:'png'});await b.close();process.stdout.write(buf.toString('base64'));})().catch(e=>{console.error(e.message);process.exit(1);});";

/// The arguments of the screenshot container for one address.
#[must_use]
pub fn screenshot_argv(url: &str) -> Vec<String> {
    vec![
        "node".to_owned(),
        "-e".to_owned(),
        SCREENSHOT_SCRIPT.to_owned(),
        "--".to_owned(),
        url.to_owned(),
    ]
}

fn now() -> chrono::NaiveDateTime {
    chrono::Utc::now().naive_utc()
}

/// One post-deploy scanner or screenshot at a time: a burst of deploys must
/// not start many Trivy pulls and scans at once (P18.S03 performance budget).
fn post_deploy_slot() -> &'static tokio::sync::Semaphore {
    static SLOT: std::sync::OnceLock<tokio::sync::Semaphore> = std::sync::OnceLock::new();
    SLOT.get_or_init(|| tokio::sync::Semaphore::new(1))
}

async fn finish_scan(
    db: &DatabaseConnection,
    row: image_scan::Model,
    status: &str,
    summary: Option<String>,
    error: Option<String>,
) -> Result<image_scan::Model, String> {
    let mut active = row.into_active_model();
    active.status = Set(status.to_owned());
    active.summary = Set(summary);
    active.error = Set(error);
    active.finished_at = Set(Some(now()));
    active.update(db).await.map_err(|e| format!("the scan row could not be finished: {e}"))
}

/// Scan one deployed image with Trivy and store the result per deployment.
pub async fn scan_image(
    db: &DatabaseConnection,
    ctx: &ServerContext,
    deployment_id: Option<&str>,
    application_id: Option<&str>,
    image: &str,
) -> Result<image_scan::Model, String> {
    let _slot = post_deploy_slot().acquire().await.ok();
    scan_image_locked(db, ctx, deployment_id, application_id, image).await
}

/// Post-deploy scan: reuse a completed scan of the same image within 24h so a
/// burst of deploys of one image runs Trivy once, not once per deployment.
pub async fn scan_image_for_deploy(
    db: &DatabaseConnection,
    ctx: &ServerContext,
    deployment_id: Option<&str>,
    application_id: Option<&str>,
    image: &str,
) -> Result<image_scan::Model, String> {
    let _slot = post_deploy_slot().acquire().await.ok();
    let cutoff = now() - chrono::Duration::hours(24);
    if let Ok(Some(prior)) = image_scan::Entity::find()
        .filter(image_scan::Column::Image.eq(image.to_owned()))
        .filter(image_scan::Column::Status.eq("done"))
        .filter(image_scan::Column::CreatedAt.gt(cutoff))
        .order_by_desc(image_scan::Column::CreatedAt)
        .one(db)
        .await
    {
        let at = now();
        let row = image_scan::ActiveModel {
            id: Set(ulid::Ulid::new().to_string()),
            deployment_id: Set(deployment_id.map(str::to_owned)),
            application_id: Set(application_id.map(str::to_owned)),
            image: Set(image.to_owned()),
            scanner: Set(prior.scanner),
            status: Set("done".to_owned()),
            summary: Set(prior.summary),
            error: Set(None),
            created_at: Set(at),
            finished_at: Set(Some(at)),
        }
        .insert(db)
        .await
        .map_err(|e| format!("the reused scan row could not be made: {e}"))?;
        return Ok(row);
    }
    scan_image_locked(db, ctx, deployment_id, application_id, image).await
}

async fn scan_image_locked(
    db: &DatabaseConnection,
    ctx: &ServerContext,
    deployment_id: Option<&str>,
    application_id: Option<&str>,
    image: &str,
) -> Result<image_scan::Model, String> {
    let row = image_scan::ActiveModel {
        id: Set(ulid::Ulid::new().to_string()),
        deployment_id: Set(deployment_id.map(str::to_owned)),
        application_id: Set(application_id.map(str::to_owned)),
        image: Set(image.to_owned()),
        scanner: Set("trivy".to_owned()),
        status: Set("running".to_owned()),
        summary: Set(None),
        error: Set(None),
        created_at: Set(now()),
        finished_at: Set(None),
    }
    .insert(db)
    .await
    .map_err(|e| format!("the scan row could not be made: {e}"))?;
    let outcome = ctx
        .docker()
        .run_ephemeral_container_to_exit(SCANNER_IMAGE, None, &scanner_argv(image), scanner_binds())
        .await;
    match outcome {
        Ok(result) if result.exit_code == 0 => match summarize_trivy_report(&result.stdout, 500) {
            Ok(summary) => {
                let text = serde_json::to_string(&summary)
                    .map_err(|e| format!("the scan summary could not be written: {e}"))?;
                finish_scan(db, row, "done", Some(text), None).await
            }
            Err(problem) => finish_scan(db, row, "failed", None, Some(problem)).await,
        },
        Ok(result) => {
            let detail: String = result.stderr.chars().take(500).collect();
            finish_scan(
                db,
                row,
                "failed",
                None,
                Some(format!(
                    "the scanner exited with code {}: {}",
                    result.exit_code,
                    detail.trim()
                )),
            )
            .await
        }
        Err(error) => {
            finish_scan(
                db,
                row,
                "failed",
                None,
                Some(format!("the scanner could not run: {error}")),
            )
            .await
        }
    }
}

/// The stored path of one deployment's screenshot, relative to the data
/// directory.
#[must_use]
pub fn screenshot_relative_path(deployment_id: &str) -> String {
    format!("screenshots/{deployment_id}.png")
}

/// The eight-byte signature every PNG file starts with.
const PNG_SIGNATURE: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];

fn png_bytes(text: &str) -> Result<Vec<u8>, String> {
    let joined: String = text.chars().filter(|ch| !ch.is_whitespace()).collect();
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(&joined)
        .map_err(|e| format!("the screenshot was not base64: {e}"))?;
    if !bytes.starts_with(&PNG_SIGNATURE) {
        return Err("the screenshot output was not a PNG".to_owned());
    }
    Ok(bytes)
}

/// Finish one screenshot row with its outcome.
async fn finish_screenshot(
    db: &DatabaseConnection,
    row: deployment_screenshot::Model,
    status: &str,
    error: Option<String>,
) -> Result<deployment_screenshot::Model, String> {
    let mut active = row.into_active_model();
    active.status = Set(status.to_owned());
    active.error = Set(error);
    active.update(db).await.map_err(|e| format!("the screenshot row could not be finished: {e}"))
}

/// Take the screenshot of one deployment at one address and store it under
/// the data directory. A deployment holds one screenshot row: capturing
/// again replaces it.
pub async fn capture_screenshot(
    db: &DatabaseConnection,
    ctx: &ServerContext,
    data_dir: &Path,
    deployment_id: &str,
    url: &str,
) -> Result<deployment_screenshot::Model, String> {
    oxploy_infra::outbound::check_url(url)
        .map_err(|why| format!("the address is refused: {why}"))?;
    let _slot = post_deploy_slot().acquire().await.ok();
    let relative = screenshot_relative_path(deployment_id);
    let existing = deployment_screenshot::Entity::find()
        .filter(deployment_screenshot::Column::DeploymentId.eq(deployment_id.to_owned()))
        .one(db)
        .await
        .ok()
        .flatten();
    let row = match existing {
        Some(row) => {
            let mut active = row.into_active_model();
            active.url = Set(url.to_owned());
            active.file_path = Set(relative.clone());
            active.status = Set("running".to_owned());
            active.error = Set(None);
            active
                .update(db)
                .await
                .map_err(|e| format!("the screenshot row could not be reopened: {e}"))?
        }
        None => deployment_screenshot::ActiveModel {
            id: Set(ulid::Ulid::new().to_string()),
            deployment_id: Set(deployment_id.to_owned()),
            url: Set(url.to_owned()),
            file_path: Set(relative.clone()),
            status: Set("running".to_owned()),
            error: Set(None),
            created_at: Set(now()),
        }
        .insert(db)
        .await
        .map_err(|e| format!("the screenshot row could not be made: {e}"))?,
    };
    let outcome = ctx
        .docker()
        .run_ephemeral_container_to_exit(SCREENSHOT_IMAGE, None, &screenshot_argv(url), Vec::new())
        .await;
    let bytes = match outcome {
        Ok(result) if result.exit_code == 0 => match png_bytes(&result.stdout) {
            Ok(bytes) => bytes,
            Err(problem) => return finish_screenshot(db, row, "failed", Some(problem)).await,
        },
        Ok(result) => {
            let detail: String = result.stderr.chars().take(300).collect();
            return finish_screenshot(
                db,
                row,
                "failed",
                Some(format!(
                    "the browser exited with code {}: {}",
                    result.exit_code,
                    detail.trim()
                )),
            )
            .await;
        }
        Err(error) => {
            return finish_screenshot(
                db,
                row,
                "failed",
                Some(format!("the browser could not run: {error}")),
            )
            .await;
        }
    };
    let path = data_dir.join(&relative);
    if let Some(parent) = path.parent()
        && let Err(error) = tokio::fs::create_dir_all(parent).await
    {
        return finish_screenshot(
            db,
            row,
            "failed",
            Some(format!("the screenshot directory could not be made: {error}")),
        )
        .await;
    }
    if let Err(error) = tokio::fs::write(&path, &bytes).await {
        return finish_screenshot(
            db,
            row,
            "failed",
            Some(format!("the screenshot could not be stored: {error}")),
        )
        .await;
    }
    finish_screenshot(db, row, "done", None).await
}

/// The data directory the worker and the panel share.
#[must_use]
pub fn data_dir() -> std::path::PathBuf {
    std::env::var("OXPLOY_DATA_DIR")
        .ok()
        .filter(|value| !value.trim().is_empty())
        .map_or_else(|| std::path::PathBuf::from("/var/lib/oxploy"), std::path::PathBuf::from)
}

/// After a successful application deploy: scan its image, then screenshot
/// its first enabled domain.
///
/// Best-effort by contract -- every failure is logged and swallowed, so a
/// scanner or browser outage never fails a deploy that already succeeded
/// (the work runs on a spawned task from the deploy path).
pub async fn after_successful_deploy(
    db: &DatabaseConnection,
    deployment_id: &str,
    application_id: &str,
    image: &str,
    server_id: Option<&str>,
) {
    let ctx = match ServerContext::resolve(db, server_id).await {
        Ok(ctx) => ctx,
        Err(error) => {
            warn!(error = %error, deployment_id, "post-deploy checks skipped: the server could not be resolved");
            return;
        }
    };
    if let Err(problem) =
        scan_image_for_deploy(db, &ctx, Some(deployment_id), Some(application_id), image).await
    {
        warn!(problem, deployment_id, image, "the post-deploy image scan failed");
    }
    let domains =
        oxploy_infra::db::services::infra::find_domains_by_application(db, application_id)
            .await
            .unwrap_or_default();
    let Some(domain) = domains.into_iter().find(|entry| entry.enabled) else {
        return;
    };
    let scheme = if domain.https { "https" } else { "http" };
    let url = format!("{scheme}://{}", domain.host);
    if let Err(problem) = capture_screenshot(db, &ctx, &data_dir(), deployment_id, &url).await {
        warn!(problem, deployment_id, "the post-deploy screenshot failed");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scanner_and_screenshot_argv_are_argument_only() {
        assert_eq!(scanner_argv("app:1")[0], "trivy");
        assert_eq!(scanner_argv("app:1").last().map(String::as_str), Some("app:1"));
        assert_eq!(
            screenshot_argv("https://x.test").last().map(String::as_str),
            Some("https://x.test")
        );
        let argv = screenshot_argv("https://x.test");
        assert_eq!(argv.first().map(String::as_str), Some("node"));
        assert_eq!(argv.get(1).map(String::as_str), Some("-e"));
        assert!(argv.iter().any(|arg| arg.contains("puppeteer")));
    }

    #[test]
    fn png_output_must_decode_to_a_png() {
        let png = base64::engine::general_purpose::STANDARD
            .encode([0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00]);
        assert!(png_bytes(&png).is_ok());
        assert!(png_bytes("not base64 at all").is_err());
    }
}
