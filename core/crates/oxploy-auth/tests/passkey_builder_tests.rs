#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! P14.S08 diagnosis (CI 2026-12-14): `POST /auth/passkey/register/start`
//! answered 500 in the browser suite. Pin what `build_webauthn` accepts for
//! the admin URLs a deployment actually has: a localhost origin with a
//! non-default port (the E2E stack) must build and start a registration.

use oxploy_auth::passkey::{build_webauthn, user_id_to_uuid};

#[test]
fn webauthn_builds_for_localhost_with_port_and_starts_registration() {
    let webauthn = build_webauthn("http://localhost:43525", "Oxploy")
        .expect("localhost with a port must build");
    let (options, _state) = webauthn
        .start_passkey_registration(
            user_id_to_uuid("01ARZ3NDEKTSV4RRFFQ69G5FAV"),
            "admin@example.com",
            "Admin",
            None,
        )
        .expect("registration challenge starts");
    assert!(!options.public_key.challenge.is_empty());
}
