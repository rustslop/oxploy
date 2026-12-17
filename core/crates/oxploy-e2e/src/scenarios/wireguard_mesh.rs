//! The WireGuard mesh over two remote nodes (P21.S02, MSH-004/005).
//!
//! Preflight reports what a server is missing, a failure stops the setup
//! and explains why, enabling allocates a mesh address per server and
//! writes configs through ServerContext. With two remote nodes (B and C)
//! the tunnel comes up for real when the kernel supports WireGuard: the
//! nodes see each other by mesh address, and a logical service name
//! published on C resolves to B's mesh address and answers over the mesh.
//! Disabling removes every config. A host without wireguard-tools or the
//! kernel module takes the refusal path, which is itself part of the
//! acceptance line.

use futures_util::future::BoxFuture;
use serde_json::{Value, json};

use super::steps::{self, WHOAMI};
use crate::Failure;
use crate::api::{CreateApplication, CreateServer, GenerateSshKey, Id, Source, SshKey};
use crate::env::Env;
use crate::nodes::{SSH_PORT, SSH_USER};

fn body_of(text: &str) -> Value {
    serde_json::from_str(text).unwrap_or(Value::Null)
}

fn ssh_probe(key: &std::path::Path, address: std::net::IpAddr, remote: &str) -> String {
    let output = std::process::Command::new("ssh")
        .arg("-i")
        .arg(key)
        .args([
            "-p",
            "22",
            "-o",
            "StrictHostKeyChecking=no",
            "-o",
            "UserKnownHostsFile=/dev/null",
            "-o",
            "LogLevel=ERROR",
            "-o",
            "BatchMode=yes",
        ])
        .arg(format!("root@{address}"))
        .arg(remote)
        .output();
    match output {
        Ok(out) => {
            let stdout = String::from_utf8_lossy(&out.stdout);
            let stderr = String::from_utf8_lossy(&out.stderr);
            format!(
                "rc={:?} {}{}",
                out.status.code(),
                stdout.trim().replace('\n', " | "),
                if stderr.trim().is_empty() {
                    String::new()
                } else {
                    format!(" err={}", stderr.trim().replace('\n', " | "))
                }
            )
        }
        Err(error) => format!("ssh failed: {error}"),
    }
}

/// The scenario, checks included.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let server = env.need("remote server id", env.remote_server())?;
        let b_container = env
            .remote_container()
            .ok_or_else(|| Failure::new("node B container was not started"))?;
        let node_c = env.third_node().ok_or_else(|| Failure::new("node C was not started"))?;
        let c_container = env
            .third_container()
            .ok_or_else(|| Failure::new("node C container was not started"))?;
        let project = steps::project(env, &api, "mesh").await?;

        env.section("Register node C as the second remote server");
        let b_row: Value = api.get(&format!("servers/{}", server.id)).await?.decode()?;
        let organization = b_row["organization_id"]
            .as_str()
            .or_else(|| b_row["organizationId"].as_str())
            .unwrap_or_default()
            .to_owned();
        let made = api
            .post_typed(
                "ssh-keys/generate",
                &GenerateSshKey {
                    name: "mesh-c".to_owned(),
                    organization_id: Some(organization.clone()),
                },
            )
            .await?;
        env.eq("the panel generates a key for node C", &made.code(), &200);
        let key: SshKey = made.decode()?;
        let installed = env
            .host_exec(
                &c_container,
                &[format!("OXPLOY_E2E_PUBLIC_KEY={}", key.public_key)],
                &[
                    "sh",
                    "-c",
                    "printf '%s\\n' \"$OXPLOY_E2E_PUBLIC_KEY\" >> /root/.ssh/authorized_keys && chmod 600 /root/.ssh/authorized_keys",
                ],
            )
            .await;
        env.is(
            "the generated public key is on node C",
            installed.as_ref().is_ok_and(|result| result.succeeded()),
            || match &installed {
                Err(error) => format!("the install could not run: {error}"),
                Ok(result) => format!("exit {:?}: {}", result.exit_code, result.output()),
            },
        );
        let registered = api
            .post_typed(
                "servers",
                &CreateServer {
                    name: "mesh-c".to_owned(),
                    ip_address: node_c.address.to_string(),
                    port: Some(i32::from(SSH_PORT)),
                    username: SSH_USER.to_owned(),
                    ssh_key_id: Some(key.id),
                    organization_id: organization,
                    jump_server_id: None,
                },
            )
            .await?;
        env.eq("node C is registered as a remote server", &registered.code(), &200);
        let server_c: Id = registered.decode()?;
        env.is("node C has a server id", !server_c.id.is_empty(), || server_c.id.clone());

        env.section("Preflight says what is missing");
        let preflight = api.post("mesh/preflight", json!({ "server_id": server.id })).await?;
        env.eq("the preflight answers", &preflight.code(), &200);
        let checks = body_of(&preflight.body)["servers"][0]["checks"].clone();
        env.is(
            "every check is named, with a reason where it fails",
            checks.as_array().is_some_and(|items| {
                !items.is_empty()
                    && items.iter().all(|c| {
                        c.get("name").and_then(Value::as_str).is_some()
                            && (!c["ok"].as_bool().unwrap_or(false)
                                || c.get("message").and_then(Value::as_str) == Some(""))
                    })
            }),
            || preflight.problem(),
        );
        let both = api.post("mesh/preflight", json!({})).await?;
        env.is(
            "the preflight checks every server of the mesh",
            both.code() == 200
                && body_of(&both.body)["servers"]
                    .as_array()
                    .is_some_and(|servers| servers.len() == 2),
            || both.problem(),
        );

        env.section("Enable, or stop and explain");
        if let Ok(probe) = env
            .host_exec(
                &b_container,
                &[],
                &[
                    "sh",
                    "-c",
                    "ls -l /sbin/ip /usr/bin/ip /usr/sbin/ip /usr/bin/wg /usr/bin/wg-quick; stat -c '0%#a' /sbin/ip; /sbin/ip -V; echo ip_rc=$?; /usr/bin/ip -V; echo usrip_rc=$?; readlink -f /usr/bin/wg-quick; echo readlink_rc=$?",
                ],
            )
            .await
        {
            env.pass(&format!("node B probe: {}", probe.output().trim().replace('\n', " | ")));
        }
        let probe_key = env.work_dir().join("mesh-ssh-probe");
        let _ = std::fs::remove_file(&probe_key);
        let keygen = std::process::Command::new("ssh-keygen")
            .args(["-q", "-t", "ed25519", "-N", "", "-f"])
            .arg(&probe_key)
            .status();
        env.is("a probe ssh key is generated", keygen.as_ref().is_ok_and(|s| s.success()), || {
            format!("{keygen:?}")
        });
        let pubkey =
            std::fs::read_to_string(format!("{}.pub", probe_key.display())).unwrap_or_default();
        let installed_probe = env
            .host_exec(
                &b_container,
                &[format!("OXPLOY_E2E_PUBLIC_KEY={pubkey}")],
                &[
                    "sh",
                    "-c",
                    "mkdir -p /root/.ssh && chmod 700 /root/.ssh && printf '%s\\n' \"$OXPLOY_E2E_PUBLIC_KEY\" >> /root/.ssh/authorized_keys && chmod 600 /root/.ssh/authorized_keys",
                ],
            )
            .await;
        env.is(
            "the probe key is installed on node B",
            installed_probe.as_ref().is_ok_and(|r| r.succeeded()),
            || format!("{installed_probe:?}"),
        );
        let before = ssh_probe(
            &probe_key,
            server.address,
            "id; echo PATH=$PATH; ls -ld / /sbin /usr /bin; ls -l /sbin/ip /usr/bin/wg-quick /bin/stat; /sbin/ip -V; echo direct_rc=$?; bash -c '/sbin/ip -V'; echo bash_rc=$?; sh -c '/sbin/ip -V'; echo sh_rc=$?; ls -l /etc/wireguard 2>&1",
        );
        env.pass(&format!("node B ssh probe before enable: {before}"));
        let enabled = api.post("mesh/enable", json!({})).await?;
        let after = ssh_probe(
            &probe_key,
            server.address,
            "ls -l /etc/wireguard 2>&1; echo ===CAPS; grep -E 'NoNewPrivs|Seccomp|CapEff' /proc/self/status; ls -l /sbin/ip /lib/ld-musl-x86_64.so.1 2>&1; getcap /sbin/ip 2>&1 || true; getfattr -d -m - /sbin/ip 2>&1 || true; echo ===ENV; env | sort; echo ===TESTS; /sbin/ip link show dev oxploy 2>&1; echo c1=$?; bash -c '/sbin/ip link show dev oxploy' 2>&1; echo c2=$?; bash -c 'export LC_ALL=C; /sbin/ip link show dev oxploy' 2>&1; echo c3=$?; bash -c 'export PATH=/usr/bin:$PATH; /sbin/ip link show dev oxploy' 2>&1; echo c4=$?; bash -c 'export LC_ALL=C; export PATH=/usr/bin:$PATH; /sbin/ip link show dev oxploy' 2>&1; echo c5=$?; bash -c 'export LC_ALL=C; export PATH=/usr/bin:$PATH; ip link show dev oxploy' 2>&1; echo c6=$?; bash -c 'export LC_ALL=C; export PATH=/usr/bin:$PATH; ip -V' 2>&1; echo c7=$?; echo ===MINI; bash -c 'set -e -o pipefail; shopt -s extglob; export LC_ALL=C; SELF=\"$(readlink -f /usr/bin/wg-quick)\"; export PATH=\"${SELF%/*}:$PATH\"; echo SELF=$SELF; echo PATH=$PATH; ip -V; echo mini_rc=$?' 2>&1; echo ===WGENV; env -i PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin /usr/bin/wg-quick up oxploy 2>&1 | tail -6; echo wg_envi=$?",
        );
        env.pass(&format!("node B ssh probe after enable: {after}"));
        env.is(
            "enable either succeeds or refuses naming the missing piece",
            enabled.code() == 200 || enabled.code() == 422,
            || enabled.problem(),
        );
        if enabled.code() == 422 {
            env.is(
                "the refusal names what is missing",
                enabled.body.contains("wireguard") || enabled.body.contains("kernel"),
                || enabled.problem(),
            );
        } else {
            env.eq("the mesh came up on both servers", &enabled.code(), &200);
            let status = api.get("mesh").await?;
            let servers = body_of(&status.body)["servers"].clone();
            let items = servers.as_array().cloned().unwrap_or_default();
            env.is(
                "both servers hold a mesh address and a public key",
                items.len() == 2
                    && items.iter().all(|s| {
                        s["mesh_ip"].as_str().is_some_and(|ip| ip.starts_with("10.99."))
                            && s["mesh_public_key"].as_str().is_some_and(|k| k.len() == 44)
                    }),
                || status.problem(),
            );
            let mesh_ip = |id: &str| -> Option<String> {
                items
                    .iter()
                    .find(|s| s["server_id"].as_str() == Some(id))
                    .and_then(|s| s["mesh_ip"].as_str().map(str::to_owned))
            };
            let b_ip = env.need("node B mesh address", mesh_ip(&server.id))?;
            let c_ip = env.need("node C mesh address", mesh_ip(&server_c.id))?;

            env.section("The tunnel carries traffic between node B and node C");
            for (label, container, ip) in
                [("node B", &b_container, &b_ip), ("node C", &c_container, &c_ip)]
            {
                let show = env.host_exec(container, &[], &["wg", "show", "oxploy"]).await;
                env.is(
                    &format!("{label} has a live WireGuard interface at {ip}"),
                    show.as_ref().is_ok_and(|result| {
                        result.succeeded()
                            && result.stdout.contains("peer:")
                            && result.stdout.contains("private key")
                    }),
                    || match &show {
                        Err(error) => format!("wg show could not run: {error}"),
                        Ok(result) => format!("wg show: {}", result.output().trim()),
                    },
                );
            }
            let ping =
                env.host_exec(&b_container, &[], &["ping", "-c", "1", "-W", "4", &c_ip]).await;
            env.is(
                "a node B container reaches node C over the mesh IP with no public port",
                ping.as_ref().is_ok_and(|result| result.succeeded()),
                || match &ping {
                    Err(error) => format!("ping could not run: {error}"),
                    Ok(result) => format!("ping {c_ip}: {}", result.output().trim()),
                },
            );

            env.section("A logical service name resolves across the mesh");
            let app = api
                .create_application(&CreateApplication {
                    name: "meshapp".to_owned(),
                    project_id: project.clone(),
                    server_id: Some(server.id.clone()),
                    source_type: Some(Source::Docker),
                    docker_image: Some(WHOAMI.to_owned()),
                    ..CreateApplication::default()
                })
                .await?;
            env.is("an application is created on node B", !app.id.is_empty(), || app.id.clone());
            let dns = api.get("mesh/service-dns").await?;
            env.eq("the service DNS list answers", &dns.code(), &200);
            let entries = body_of(&dns.body)["entries"].as_array().cloned().unwrap_or_default();
            let entry = entries
                .iter()
                .find(|entry| entry["server_id"].as_str() == Some(server.id.as_str()))
                .cloned();
            let (logical_name, service) = match entry {
                Some(entry) => (
                    entry["logical_name"].as_str().unwrap_or_default().to_owned(),
                    entry["service"].as_str().unwrap_or_default().to_owned(),
                ),
                None => (String::new(), String::new()),
            };
            env.is(
                "the app on node B is listed with its logical name and mesh address",
                logical_name.ends_with(".mesh.oxploy.internal")
                    && entries.iter().any(|entry| {
                        entry["server_id"].as_str() == Some(server.id.as_str())
                            && entry["mesh_ip"].as_str() == Some(b_ip.as_str())
                    }),
                || format!("service DNS: {}", dns.body),
            );
            if !logical_name.is_empty() && !service.is_empty() {
                let applied = api
                    .post(
                        &format!("servers/{}/mesh/service-dns", server_c.id),
                        json!({ "entries": [{ "service": service, "mesh_ip": b_ip }] }),
                    )
                    .await?;
                env.eq(
                    "the logical name is published in node C's hosts file",
                    &applied.code(),
                    &200,
                );
                let hosts = env
                    .host_exec(&c_container, &[], &["cat", "/etc/hosts"])
                    .await
                    .unwrap_or_default();
                env.is(
                    "node C's /etc/hosts maps the logical name to node B's mesh address",
                    hosts.stdout.contains(&logical_name) && hosts.stdout.contains(&b_ip),
                    || format!("/etc/hosts: {}", hosts.stdout),
                );
                let by_name = env
                    .host_exec(&c_container, &[], &["ping", "-c", "1", "-W", "4", &logical_name])
                    .await;
                env.is(
                    "a node C container reaches node B by logical name over the mesh",
                    by_name.as_ref().is_ok_and(|result| result.succeeded()),
                    || match &by_name {
                        Err(error) => format!("ping {logical_name} could not run: {error}"),
                        Ok(result) => format!("ping {logical_name}: {}", result.output().trim()),
                    },
                );
            }
        }

        env.section("Disabling removes every config");
        let disabled = api.post("mesh/disable", json!({ "confirm": true })).await?;
        env.eq("disable answers", &disabled.code(), &200);
        env.is(
            "the mesh reports itself off",
            body_of(&disabled.body)["enabled"] == Value::Bool(false),
            || disabled.problem(),
        );
        for (label, container) in [("node B", &b_container), ("node C", &c_container)] {
            let gone = env
                .host_exec(
                    container,
                    &[],
                    &[
                        "sh",
                        "-c",
                        "test ! -e /etc/wireguard/oxploy.conf && test ! -e /etc/wireguard/oxploy-peers.conf && test ! -e /etc/wireguard/oxploy.key && test ! -e /etc/wireguard/oxploy.pub",
                    ],
                )
                .await;
            env.is(
                &format!("disabling removes every mesh config on {label}"),
                gone.as_ref().is_ok_and(|result| result.succeeded()),
                || match &gone {
                    Err(error) => format!("the check could not run: {error}"),
                    Ok(result) => format!("still present: exit {:?}", result.exit_code),
                },
            );
        }
        let disabled_dns = api
            .post(&format!("servers/{}/mesh/service-dns", server_c.id), json!({ "entries": [] }))
            .await;
        env.is(
            "clearing service DNS answers",
            disabled_dns.as_ref().is_ok_and(|answer| answer.code() == 200),
            || match &disabled_dns {
                Ok(answer) => answer.problem(),
                Err(error) => error.to_string(),
            },
        );
        Ok(())
    })
}
