//! The two-node topology (P01.S04).
//!
//! Node A is the Docker-in-Docker host the product under test calls its local
//! server: every environment has it. Node B is a second one that also runs
//! `sshd`, on a network of the run's own and on no other. The product reaches
//! it over SSH there, as a remote server. The runner reaches both daemons
//! directly, so a scenario can ask each node what it holds, and does not have
//! to take the product's word for where something landed.

use std::io::Cursor;
use std::net::IpAddr;

use crate::docker::Spec;

/// How many nodes a scenario's environment has.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Topology {
    /// Node A alone.
    #[default]
    OneNode,
    /// Node A and node B. Node B is up, and registered as a remote server
    /// through the API, before the scenario starts.
    TwoNodes,
    /// Node A, node B and node C. Node C is up on the test network too but
    /// is not registered by the runner: a jump-host scenario registers it
    /// itself, behind node B as its jump server (P03.S07).
    ThreeNodes,
}

/// A node of the topology.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Node {
    /// The Docker-in-Docker host the product uses as its local server.
    A,
    /// The second Docker-in-Docker host, with `sshd`: a remote server.
    B,
    /// The third Docker-in-Docker host, with `sshd`: behind node B.
    C,
}

impl Node {
    /// Its name, as a check line says it.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::A => "node A",
            Self::B => "node B",
            Self::C => "node C",
        }
    }

    /// The other node.
    #[must_use]
    pub const fn other(self) -> Self {
        match self {
            // Placement pairs are A/B; node C is asked about directly.
            Self::A | Self::C => Self::B,
            Self::B => Self::A,
        }
    }
}

/// The role of node B's container, and the end of its name.
pub const REMOTE_ROLE: &str = "remote";

/// The port node B's `sshd` listens on.
pub const SSH_PORT: u16 = 22;

/// The user node B's `sshd` lets in with the generated key.
pub const SSH_USER: &str = "root";

/// What node B runs when it starts, as the command of its container.
///
/// A host key for its `sshd`, `sshd` itself with passwords off, then the
/// image's own entrypoint, which starts the daemon and replaces this shell.
/// The daemon is told `--tls=false` on purpose: without it Docker slows its
/// own start down to warn about the unauthenticated listener.
pub const NODE_B_COMMAND: &str = "set -eu
[ -f /etc/ssh/ssh_host_ed25519_key ] || ssh-keygen -q -t ed25519 -N '' -f /etc/ssh/ssh_host_ed25519_key
mkdir -p /root/.ssh && chmod 700 /root/.ssh
/usr/sbin/sshd -E /var/log/sshd.log -o PermitRootLogin=prohibit-password -o PasswordAuthentication=no -o KbdInteractiveAuthentication=no -o AllowStreamLocalForwarding=yes -o AllowTcpForwarding=yes
exec /usr/local/bin/dockerd-entrypoint.sh --tls=false --insecure-registry=172.16.0.0/12 --insecure-registry=10.0.0.0/8 --insecure-registry=192.168.0.0/16";

/// Where node B writes what its `sshd` says.
pub const SSHD_LOG: &str = "/var/log/sshd.log";

/// The name of the network of a run, the test network: node B's only one.
#[must_use]
pub fn test_network(run_id: &str) -> String {
    format!("oxploy-e2e-{run_id}")
}

/// Node B's container: on the test network alone, with no port published.
#[must_use]
pub fn node_b_spec<'a>(run_id: &str, network: &'a str, image: &'a str) -> Spec<'a> {
    Spec {
        run_id: run_id.to_owned(),
        role: REMOTE_ROLE,
        image,
        // An empty value switches TLS off, as it does for node A.
        env: vec!["DOCKER_TLS_CERTDIR=".to_owned()],
        cmd: vec!["sh".to_owned(), "-c".to_owned(), NODE_B_COMMAND.to_owned()],
        privileged: true,
        binds: Vec::new(),
        ports: Vec::new(),
        network: Some(network),
        static_ip: None,
        fixed_ports: false,
    }
}

/// The image node B runs: the Docker-in-Docker image `dind` with OpenSSH's
/// server added, under a tag of its own. The tag is the base's, so another
/// base is another image.
#[must_use]
pub fn sshd_image(dind: &str) -> String {
    let last_segment = dind.rsplit('/').next().unwrap_or(dind);
    let tag = match last_segment.rsplit_once(':') {
        Some((_, after)) => after.strip_prefix("sha256:").unwrap_or(after),
        None => "latest",
    };
    // The -fwd12 suffix: node B's sshd must allow the streamlocal forwarding
    // Oxploy's Docker tunnel uses, which stock sshd_config denies
    // ("Received request to connect to path /var/run/docker.sock, but the
    // request was denied"; appending at the end is not enough because
    // Alpine's config sets AllowTcpForwarding no first and sshd uses the
    // first value), and it carries nftables for network policies, bash and
    // wireguard-tools for the mesh, iputils so the mesh scenario can probe the dataplane, and coreutils/iproute2 for wg-quick (with ip copied into /usr/bin, where wg-quick's PATH finds it: in the harness bash was refused /sbin/ip with EACCES even though ip ran directly), so an image built without them is not reused.
    format!("oxploy-e2e/dind-sshd:{tag}-fwd12")
}

/// A Docker build context with one file in it, the `Dockerfile` of
/// [`sshd_image`].
///
/// # Errors
///
/// When the archive cannot be written, which needs memory to run out.
pub fn build_context(dind: &str) -> Result<Vec<u8>, std::io::Error> {
    // AllowStreamLocalForwarding: Oxploy reaches node B's Docker daemon
    // through an SSH streamlocal channel to /var/run/docker.sock (P04.S07,
    // via ServerContext's tunnel); stock sshd denies it.
    let dockerfile = format!(
        "FROM {dind}\nRUN apk add --no-cache openssh-server nftables bash wireguard-tools iputils coreutils iproute2 && for app in readlink stat basename dirname sed awk grep cat cut tr head tail; do rm -rf /usr/bin/$app /bin/$app && cp /bin/busybox /usr/bin/$app && chmod 755 /usr/bin/$app && ln -s /usr/bin/$app /bin/$app; done && cp /sbin/ip /usr/bin/ip && chmod 755 /sbin/ip /usr/bin/ip /usr/bin/wg /usr/bin/wg-quick /usr/sbin/sshd && {{ printf 'AllowStreamLocalForwarding yes\\nAllowTcpForwarding yes\\n'; cat /etc/ssh/sshd_config; }} > /tmp/sshd_config.new && mv /tmp/sshd_config.new /etc/ssh/sshd_config\n"
    );
    let mut archive = tar::Builder::new(Vec::new());
    let mut header = tar::Header::new_gnu();
    header.set_path("Dockerfile")?;
    header.set_size(dockerfile.len() as u64);
    header.set_mode(0o644);
    header.set_cksum();
    archive.append(&header, Cursor::new(dockerfile.as_bytes()))?;
    archive.into_inner()
}

/// A node B that is up: how to reach it.
#[derive(Debug, Clone)]
pub struct RemoteNode {
    /// Its container: `oxploy-e2e-<run id>-remote`.
    pub name: String,
    /// Its address on the test network, which is the only place it answers.
    pub address: IpAddr,
}

impl RemoteNode {
    /// Where its `sshd` answers: what the product is given as the server's address and port.
    #[must_use]
    pub fn ssh(&self) -> std::net::SocketAddr {
        std::net::SocketAddr::new(self.address, SSH_PORT)
    }
}

/// Node B as the API knows it: registered as a remote server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteServer {
    /// Its id at the API: what a resource's `server_id` names.
    pub id: String,
    /// Its address on the test network.
    pub address: IpAddr,
}

/// Where something is in the two-node topology: what each node's Docker
/// holds whose name contains a needle, as [`crate::docker::Inventory::named`]
/// lists it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Placement {
    /// What node A holds.
    a: Vec<String>,
    /// What node B holds.
    b: Vec<String>,
}

impl Placement {
    /// A placement from what each node holds.
    #[must_use]
    pub fn new(a: Vec<String>, b: Vec<String>) -> Self {
        Self { a, b }
    }

    /// What `node` holds.
    #[must_use]
    pub fn on(&self, node: Node) -> &[String] {
        match node {
            Node::A => &self.a,
            Node::B => &self.b,
            // Placement pairs are A/B; node C is asked about directly.
            Node::C => &[],
        }
    }

    /// "This exists on `node` and not on the other one": `Ok` when exactly
    /// that, and what is wrong with it otherwise, for the line of a failed
    /// check. `needle` is what was looked for.
    pub fn only_on(&self, needle: &str, node: Node) -> Result<(), String> {
        let other = node.other();
        match (!self.on(node).is_empty(), !self.on(other).is_empty()) {
            (true, false) => Ok(()),
            (true, true) => {
                Err(format!("{} holds it too: {}", other.name(), listed(self.on(other))))
            }
            (false, true) => Err(format!(
                "{} holds no {needle}; {} holds {}",
                node.name(),
                other.name(),
                listed(self.on(other))
            )),
            (false, false) => Err(format!("neither node holds {needle}")),
        }
    }

    /// Both nodes and what they hold, on one line.
    #[must_use]
    pub fn describe(&self) -> String {
        format!("node A: {}; node B: {}", held(&self.a), held(&self.b))
    }
}

fn listed(names: &[String]) -> String {
    names.join(", ")
}

fn held(names: &[String]) -> String {
    if names.is_empty() { "nothing".to_owned() } else { listed(names) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read as _;

    /// The acceptance line of P01.S04: "A helper can assert 'this service
    /// exists on node B and not on node A'."
    #[test]
    fn a_service_can_be_asserted_to_exist_on_node_b_and_not_on_node_a() {
        let on_b = Placement::new(
            Vec::new(),
            vec!["service oxploy-seed".to_owned(), "container oxploy-seed.1.abc".to_owned()],
        );
        assert_eq!(on_b.only_on("oxploy-seed", Node::B), Ok(()));
        assert_eq!(on_b.on(Node::B), ["service oxploy-seed", "container oxploy-seed.1.abc"]);
        assert_eq!(on_b.on(Node::A), Vec::<String>::new());

        // On both nodes is not "on node B and not on node A".
        let on_both = Placement::new(
            vec!["service oxploy-seed".to_owned()],
            vec!["service oxploy-seed".to_owned()],
        );
        assert_eq!(
            on_both.only_on("oxploy-seed", Node::B),
            Err("node A holds it too: service oxploy-seed".to_owned())
        );
        assert_eq!(
            on_both.only_on("oxploy-seed", Node::A),
            Err("node B holds it too: service oxploy-seed".to_owned())
        );

        // On node A alone: what a deploy that ignores its server looks like.
        let on_a = Placement::new(
            vec!["service oxploy-seed".to_owned(), "container oxploy-seed.1.abc".to_owned()],
            Vec::new(),
        );
        assert_eq!(
            on_a.only_on("oxploy-seed", Node::B),
            Err(
                "node B holds no oxploy-seed; node A holds service oxploy-seed, container oxploy-seed.1.abc"
                    .to_owned()
            )
        );
        assert_eq!(on_a.only_on("oxploy-seed", Node::A), Ok(()));

        // On neither node: there is nothing to assert about.
        assert_eq!(
            Placement::default().only_on("oxploy-seed", Node::B),
            Err("neither node holds oxploy-seed".to_owned())
        );
    }

    #[test]
    fn a_placement_says_what_each_node_holds() {
        let placed = Placement::new(vec!["service oxploy-app".to_owned()], Vec::new());
        assert_eq!(placed.describe(), "node A: service oxploy-app; node B: nothing");
        assert_eq!(Placement::default().describe(), "node A: nothing; node B: nothing");
    }

    #[test]
    fn the_nodes_are_named_and_each_knows_the_other() {
        assert_eq!(Node::A.name(), "node A");
        assert_eq!(Node::B.name(), "node B");
        assert_eq!(Node::A.other(), Node::B);
        assert_eq!(Node::B.other(), Node::A);
        assert_eq!(Topology::default(), Topology::OneNode);
    }

    #[test]
    fn a_remote_node_is_reached_over_ssh_at_its_own_address() {
        let node = RemoteNode {
            name: "oxploy-e2e-run1-remote".to_owned(),
            address: "172.18.0.2".parse().unwrap(),
        };
        assert_eq!(node.ssh(), "172.18.0.2:22".parse().unwrap());
    }

    #[test]
    fn node_b_is_on_the_test_network_alone_and_publishes_no_port() {
        let image = sshd_image("docker:29-dind");
        let spec = node_b_spec("run1", "oxploy-e2e-run1", &image);
        assert_eq!(spec.role, "remote");
        assert_eq!(spec.network, Some("oxploy-e2e-run1"));
        assert!(
            spec.ports.is_empty(),
            "its sshd and its daemon are reached on the test network only"
        );
        assert!(spec.privileged, "it runs a Docker daemon, as node A does");
        assert_eq!(spec.binds, Vec::<String>::new());
        assert_eq!(spec.env, ["DOCKER_TLS_CERTDIR="]);
        assert_eq!(spec.image, sshd_image("docker:29-dind"));
        assert_eq!(spec.run_id, "run1");
        assert_eq!(spec.cmd, ["sh".to_owned(), "-c".to_owned(), NODE_B_COMMAND.to_owned()]);
    }

    /// What node B runs at start, read in order: a host key, the directory
    /// for the key the product generates, `sshd` with passwords off, then the
    /// image's own entrypoint, which starts the daemon and replaces the shell.
    #[test]
    fn node_b_starts_sshd_and_then_its_docker_daemon() {
        let steps: Vec<&str> = NODE_B_COMMAND.lines().collect();
        assert_eq!(steps.len(), 5, "{NODE_B_COMMAND}");
        assert_eq!(steps[0], "set -eu");
        assert!(steps[1].contains("ssh-keygen -q -t ed25519 -N ''"), "{}", steps[1]);
        assert_eq!(
            steps[2], "mkdir -p /root/.ssh && chmod 700 /root/.ssh",
            "the key the product generates is installed here"
        );
        let sshd = steps[3];
        assert!(sshd.starts_with("/usr/sbin/sshd -E /var/log/sshd.log "), "{sshd}");
        assert!(sshd.contains("-o PermitRootLogin=prohibit-password "), "{sshd}");
        assert!(sshd.contains("-o PasswordAuthentication=no "), "{sshd}");
        assert!(sshd.contains("-o KbdInteractiveAuthentication=no"), "{sshd}");
        // The product tunnels node B's Docker socket over SSH
        // (`direct-streamlocal`): a provisioned server permits it.
        assert!(sshd.contains("-o AllowStreamLocalForwarding=yes"), "{sshd}");
        assert!(sshd.contains("-o AllowTcpForwarding=yes"), "{sshd}");
        assert!(!sshd.contains(" -D"), "it goes to the background: {sshd}");
        assert_eq!(
            steps[4],
            "exec /usr/local/bin/dockerd-entrypoint.sh --tls=false --insecure-registry=172.16.0.0/12 --insecure-registry=10.0.0.0/8 --insecure-registry=192.168.0.0/16",
            "the daemon is what the container is in the end, told on purpose that it has no TLS"
        );
        assert!(
            !NODE_B_COMMAND.contains("apk add"),
            "the image carries sshd: a start installs nothing"
        );
    }

    #[test]
    fn the_test_network_is_named_after_the_run() {
        assert_eq!(test_network("01hzx"), "oxploy-e2e-01hzx");
    }

    #[test]
    fn the_sshd_image_is_the_docker_in_docker_image_under_a_name_of_its_own() {
        assert_eq!(sshd_image("docker:29-dind"), "oxploy-e2e/dind-sshd:29-dind-fwd12");
        assert_eq!(
            sshd_image("registry.example:5000/docker:28-dind"),
            "oxploy-e2e/dind-sshd:28-dind-fwd12"
        );
        // Pinned by digest: the digest names the image then.
        assert_eq!(
            sshd_image("docker:29-dind@sha256:0123abcd"),
            "oxploy-e2e/dind-sshd:0123abcd-fwd12"
        );
        assert_eq!(sshd_image("registry.example:5000/docker"), "oxploy-e2e/dind-sshd:latest-fwd12");
        assert_eq!(
            sshd_image("docker"),
            "oxploy-e2e/dind-sshd:latest-fwd12",
            "no tag means latest"
        );
    }

    #[test]
    fn the_build_context_holds_the_dockerfile_and_nothing_else() {
        let context = build_context("docker:29-dind").unwrap();
        let mut archive = tar::Archive::new(context.as_slice());
        let mut entries = archive.entries().unwrap();
        let mut entry = entries.next().unwrap().unwrap();
        assert_eq!(entry.path().unwrap().to_str(), Some("Dockerfile"));
        let mut dockerfile = String::new();
        entry.read_to_string(&mut dockerfile).unwrap();
        assert!(dockerfile.contains("AllowStreamLocalForwarding yes"), "{dockerfile}");
        assert!(
            dockerfile.starts_with("FROM docker:29-dind\nRUN apk add --no-cache openssh-server"),
            "{dockerfile}"
        );
        assert!(entries.next().is_none());
    }
}
