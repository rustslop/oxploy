//! Known exploit signatures (P25.S02, EDG-004).
//!
//! A table of probe paths and scanner user agents that are never part of
//! a healthy app's traffic. Off by default; a project turns the table on
//! in `block` mode (answer 403) or `log_only` mode (record and allow).
//!
//! The entries are the well-known probe paths scanners have used for
//! years (`.env`, `.git`, WordPress admin, actuator endpoints, …) plus
//! scanner user-agent names. The table itself is Oxploy's own; the
//! behaviour (match, then block or log per project setting) follows
//! Temps' `temps-signatures`, Copyright Temps Contributors, licensed MIT
//! OR Apache-2.0 (see `NOTICE`).

use serde::Serialize;

/// One known probe: what it is called, why it is here, and what matches.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Signature {
    /// Short name, for logs and the UI.
    pub name: &'static str,
    /// The family it belongs to (credential exposure, CMS probe, …).
    pub category: &'static str,
    /// Lowercase substrings matched against the normalized path.
    pub path_contains: &'static [&'static str],
    /// Lowercase substrings matched against the user agent, when the
    /// signature is a scanner rather than a path.
    pub user_agent_contains: &'static [&'static str],
}

/// The catalogue. Order matters only for display: a request can match
/// several signatures and all of them are reported.
pub const SIGNATURES: &[Signature] = &[
    Signature {
        name: "env-file",
        category: "credential-exposure",
        path_contains: &["/.env"],
        user_agent_contains: &[],
    },
    Signature {
        name: "git-directory",
        category: "credential-exposure",
        path_contains: &["/.git/"],
        user_agent_contains: &[],
    },
    Signature {
        name: "git-config",
        category: "credential-exposure",
        path_contains: &["/.git/config"],
        user_agent_contains: &[],
    },
    Signature {
        name: "svn-directory",
        category: "credential-exposure",
        path_contains: &["/.svn/"],
        user_agent_contains: &[],
    },
    Signature {
        name: "ds-store",
        category: "credential-exposure",
        path_contains: &["/.ds_store"],
        user_agent_contains: &[],
    },
    Signature {
        name: "aws-credentials",
        category: "credential-exposure",
        path_contains: &["/.aws/credentials"],
        user_agent_contains: &[],
    },
    Signature {
        name: "docker-config",
        category: "credential-exposure",
        path_contains: &["/.docker/config"],
        user_agent_contains: &[],
    },
    Signature {
        name: "kube-config",
        category: "credential-exposure",
        path_contains: &["/.kube/config"],
        user_agent_contains: &[],
    },
    Signature {
        name: "ssh-directory",
        category: "credential-exposure",
        path_contains: &["/.ssh/"],
        user_agent_contains: &[],
    },
    Signature {
        name: "npmrc-file",
        category: "credential-exposure",
        path_contains: &["/.npmrc"],
        user_agent_contains: &[],
    },
    Signature {
        name: "wordpress-admin",
        category: "cms-probe",
        path_contains: &["/wp-admin", "/wp-login.php"],
        user_agent_contains: &[],
    },
    Signature {
        name: "wordpress-xmlrpc",
        category: "cms-probe",
        path_contains: &["/xmlrpc.php"],
        user_agent_contains: &[],
    },
    Signature {
        name: "wordpress-content",
        category: "cms-probe",
        path_contains: &["/wp-content/plugins/", "/wp-content/themes/"],
        user_agent_contains: &[],
    },
    Signature {
        name: "phpmyadmin",
        category: "cms-probe",
        path_contains: &["/phpmyadmin"],
        user_agent_contains: &[],
    },
    Signature {
        name: "phpinfo",
        category: "info-disclosure",
        path_contains: &["phpinfo.php", "phpinfo()"],
        user_agent_contains: &[],
    },
    Signature {
        name: "server-status",
        category: "info-disclosure",
        path_contains: &["/server-status", "/server-info"],
        user_agent_contains: &[],
    },
    Signature {
        name: "actuator-env",
        category: "info-disclosure",
        path_contains: &["/actuator/env", "/actuator/heapdump", "/actuator/configprops"],
        user_agent_contains: &[],
    },
    Signature {
        name: "debug-endpoints",
        category: "info-disclosure",
        path_contains: &["/__debug", "/debug/pprint", "/telescope"],
        user_agent_contains: &[],
    },
    Signature {
        name: "wp-json-users",
        category: "info-disclosure",
        path_contains: &["/wp-json/wp/v2/users"],
        user_agent_contains: &[],
    },
    Signature {
        name: "etc-passwd-probe",
        category: "path-traversal",
        path_contains: &["/etc/passwd", "etc/passwd"],
        user_agent_contains: &[],
    },
    Signature {
        name: "win-ini-probe",
        category: "path-traversal",
        path_contains: &["win.ini"],
        user_agent_contains: &[],
    },
    Signature {
        name: "proc-self-environ",
        category: "path-traversal",
        path_contains: &["/proc/self/environ"],
        user_agent_contains: &[],
    },
    Signature {
        name: "shell-upload-paths",
        category: "upload-probe",
        path_contains: &["/uploads/shell", "shell.php", "c99.php", "r57.php"],
        user_agent_contains: &[],
    },
    Signature {
        name: "manager-html",
        category: "admin-probe",
        path_contains: &["/manager/html", "/manager/text"],
        user_agent_contains: &[],
    },
    Signature {
        name: "solr-admin",
        category: "admin-probe",
        path_contains: &["/solr/admin", "/solr/select"],
        user_agent_contains: &[],
    },
    Signature {
        name: "jenkins-scrape",
        category: "admin-probe",
        path_contains: &["/jenkins", "/hudson"],
        user_agent_contains: &[],
    },
    Signature {
        name: "eval-endpoint",
        category: "rce-probe",
        path_contains: &["eval-stdin.php"],
        user_agent_contains: &[],
    },
    Signature {
        name: "sqlmap",
        category: "scanner",
        path_contains: &[],
        user_agent_contains: &["sqlmap"],
    },
    Signature {
        name: "nikto",
        category: "scanner",
        path_contains: &[],
        user_agent_contains: &["nikto"],
    },
    Signature {
        name: "nmap",
        category: "scanner",
        path_contains: &[],
        user_agent_contains: &["nmap scripting engine", "mozilla/5.0 (compatible; nmap"],
    },
    Signature {
        name: "masscan",
        category: "scanner",
        path_contains: &[],
        user_agent_contains: &["masscan"],
    },
    Signature {
        name: "zgrab",
        category: "scanner",
        path_contains: &[],
        user_agent_contains: &["zgrab"],
    },
    Signature {
        name: "nuclei",
        category: "scanner",
        path_contains: &[],
        user_agent_contains: &["nuclei"],
    },
    Signature {
        name: "hydra",
        category: "scanner",
        path_contains: &[],
        user_agent_contains: &["hydra"],
    },
    Signature {
        name: "wpscan",
        category: "scanner",
        path_contains: &[],
        user_agent_contains: &["wpscan"],
    },
    Signature {
        name: "dirbuster-gobuster",
        category: "scanner",
        path_contains: &[],
        user_agent_contains: &["dirbuster", "gobuster"],
    },
    Signature {
        name: "nessus-openvas",
        category: "scanner",
        path_contains: &[],
        user_agent_contains: &["nessus", "openvas"],
    },
];

/// Every signature a request matches: the normalized path and the raw
/// query (both lowercased for the match) plus the user agent.
#[must_use]
pub fn find_signatures(path: &str, raw_query: &str, user_agent: &str) -> Vec<&'static Signature> {
    let haystack = format!("{}?{}", path.to_ascii_lowercase(), raw_query.to_ascii_lowercase());
    let agent = user_agent.to_ascii_lowercase();
    SIGNATURES
        .iter()
        .filter(|sig| {
            sig.path_contains.iter().any(|p| haystack.contains(p))
                || sig.user_agent_contains.iter().any(|p| agent.contains(p))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_probes_match() {
        let hits = find_signatures("/.env", "", "Mozilla/5.0");
        assert!(hits.iter().any(|s| s.name == "env-file"), "{hits:?}");
        let hits = find_signatures("/wp-login.php", "redirect_to=/", "Mozilla/5.0");
        assert!(hits.iter().any(|s| s.name == "wordpress-admin"));
        let hits = find_signatures("/", "", "sqlmap/1.7");
        assert!(hits.iter().any(|s| s.name == "sqlmap"));
        // The traversal probe hides in the query of a normalized path.
        let hits = find_signatures("/download", "file=../../etc/passwd", "Mozilla/5.0");
        assert!(hits.iter().any(|s| s.name == "etc-passwd-probe"));
    }

    #[test]
    fn ordinary_traffic_matches_nothing() {
        assert_eq!(
            find_signatures("/", "", "Mozilla/5.0 (X11; Linux x86_64)"),
            [] as [&Signature; 0]
        );
        assert_eq!(
            find_signatures("/blog/hello-world", "page=2", "Mozilla/5.0"),
            [] as [&Signature; 0]
        );
        assert_eq!(find_signatures("/api/v1/users", "", "MyApp/1.0"), [] as [&Signature; 0]);
    }

    #[test]
    fn catalogue_is_well_formed() {
        assert!(SIGNATURES.len() >= 30);
        for sig in SIGNATURES {
            assert!(!sig.name.is_empty() && !sig.category.is_empty());
            assert!(!sig.path_contains.is_empty() || !sig.user_agent_contains.is_empty());
            for needle in sig.path_contains.iter().chain(sig.user_agent_contains.iter()) {
                assert_eq!(*needle, needle.to_ascii_lowercase(), "{needle} must be lowercase");
            }
        }
    }
}
