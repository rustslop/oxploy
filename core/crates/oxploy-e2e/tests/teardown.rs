//! The acceptance line "containers are removed afterwards, even on failure",
//! through the real runner: a scenario that cannot pass leaves nothing on the
//! daemon, and says what it saw before it goes (the server log, then
//! `docker service ps`).
//!
//! It needs a Docker daemon and pulls three images, so it is not part of
//! `cargo test --workspace`:
//!
//! ```text
//! cd core && cargo test -p oxploy-e2e --test teardown -- --ignored --nocapture
//! ```
//!
//! The runner has to run on the Docker host itself: its throwaway containers
//! publish their ports on that host's loopback alone, which no other machine
//! reaches. So the test has to run there too, as `just e2e` has the runner
//! run there through `OXPLOY_E2E_SSH`.

#![allow(clippy::unwrap_used, clippy::panic)]

use std::collections::HashMap;

use bollard::Docker;
use bollard::query_parameters::ListContainersOptionsBuilder;

#[test]
#[ignore = "needs a Docker daemon and pulls three images: run it with `cargo test -p oxploy-e2e --test teardown -- --ignored --nocapture`"]
fn a_failed_scenario_removes_its_containers() {
    tokio::runtime::Runtime::new().unwrap().block_on(async {
        let work = tempfile::tempdir().unwrap();
        // An `oxploy` that fails at once: every later step is missing, so the scenario cannot pass.
        let fake_oxploy = work.path().join("oxploy");
        std::fs::write(
            &fake_oxploy,
            "#!/bin/sh\necho 'e2e: this binary is a stand-in' >&2\nexit 3\n",
        )
        .unwrap();
        let mut permissions = std::fs::metadata(&fake_oxploy).unwrap().permissions();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            permissions.set_mode(0o755);
        }
        std::fs::set_permissions(&fake_oxploy, permissions).unwrap();

        let output = tokio::process::Command::new(env!("CARGO_BIN_EXE_oxploy-e2e"))
            .arg("doctor")
            .env("OXPLOY_BIN", &fake_oxploy)
            .env("OXPLOY_E2E_WORK_ROOT", work.path().join("runs"))
            .output()
            .await
            .unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout).to_string();

        // 1. The run failed.
        assert_eq!(output.status.code(), Some(1), "stdout:\n{stdout}");
        // 2. It failed at the first product step, which runs after the containers came up.
        assert!(
            stdout.contains("FAIL   migrations apply to an empty Postgres"),
            "stdout:\n{stdout}"
        );
        assert!(stdout.contains("scenario doctor: FAIL"), "stdout:\n{stdout}");
        // 3. The runner says what it saw, then what it removed: the server log, `docker service ps`, the teardown.
        //    Neither dump has anything to show here, since the product never started; the sections are there all the same, and say so.
        let at = |marker: &str| {
            stdout
                .find(marker)
                .unwrap_or_else(|| panic!("no {marker:?} in:\n{stdout}"))
        };
        let dump = at("---- server log: ");
        let ps = at("---- docker service ps ----");
        let teardown = at("removed 3 container(s)");
        assert!(
            dump < ps && ps < teardown,
            "the server log dump, `docker service ps` and the teardown are out of order in:\n{stdout}"
        );
        // 4. Nothing of this run is left on the daemon.
        let first = stdout.lines().next().unwrap();
        let Some(run_id) =
            first.strip_prefix("run ").and_then(|rest| rest.split_once(':')).map(|(id, _)| id)
        else {
            panic!("the runner names its run on the first line, got: {first}");
        };
        let docker = Docker::connect_with_defaults().unwrap();
        let leftover = docker
            .list_containers(Some(
                ListContainersOptionsBuilder::default()
                    .all(true)
                    .filters(&HashMap::from([(
                        "label".to_owned(),
                        vec![format!("oxploy-e2e.run={run_id}")],
                    )]))
                    .build(),
            ))
            .await
            .unwrap();
        assert!(leftover.is_empty(), "left behind: {leftover:?}");
    });
}
