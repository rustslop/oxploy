//! Which requests are destructive, and so need a step-up confirmation when the
//! instance asks for it (IAM-035).

/// The header a session sends to prove it confirmed again: its value is the
/// grant `POST /auth/step-up` answered.
pub const STEP_UP_HEADER: &str = "x-oxploy-step-up";

/// How many seconds a step-up grant lasts.
pub const STEP_UP_GRANT_SECS: i64 = 300;

/// The last segment of the routes that exist only to remove or overwrite
/// something. Every `DELETE` needs no list: it is destructive by itself.
const DESTRUCTIVE_SEGMENTS: &[&str] = &[
    "bulk-delete",
    "clean-all",
    "clear-deployments",
    "clean-deployment-queue",
    "clean-docker-builder",
    "clean-docker-prune",
    "clean-monitoring",
    "clean-queues",
    "clean-ssh-key",
    "clean-stopped-containers",
    "clean-unused-images",
    "clean-unused-volumes",
    "prune",
    "restore",
    "restore-with-logs",
];

/// Whether a request destroys something.
///
/// When the instance asks for a step-up confirmation, such a request needs
/// one: every `DELETE`, and the writes whose route exists to remove or
/// overwrite. `raw_path` is the full path of the request, with or without the
/// `/api/v1` prefix.
#[must_use]
pub fn is_destructive_request(method: &str, raw_path: &str) -> bool {
    if method == "DELETE" {
        return true;
    }
    if !matches!(method, "POST" | "PUT" | "PATCH") {
        return false;
    }
    let path = raw_path.strip_prefix("/api/v1").unwrap_or(raw_path);
    let path = path.trim_end_matches('/');
    let Some((_, last)) = path.rsplit_once('/') else {
        return false;
    };
    path.contains("/restore/") || path.ends_with("/restore") || DESTRUCTIVE_SEGMENTS.contains(&last)
}
