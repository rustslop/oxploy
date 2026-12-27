#![allow(clippy::unwrap_used)]

use std::process::{Command, Output};

fn agent(argument: &str) -> Output {
    Command::new(env!("CARGO_BIN_EXE_oxploy-agent")).arg(argument).env_clear().output().unwrap()
}

#[test]
fn version_and_help_are_answered_without_starting() {
    for argument in ["--version", "-V"] {
        let out = agent(argument);
        assert!(out.status.success(), "{out:?}");
        assert_eq!(
            String::from_utf8(out.stdout).unwrap(),
            format!("oxploy-agent {}\n", env!("CARGO_PKG_VERSION"))
        );
        assert_eq!(out.stderr, Vec::<u8>::new());
    }
    for argument in ["--help", "-h"] {
        let out = agent(argument);
        assert!(out.status.success(), "{out:?}");
        assert!(String::from_utf8(out.stdout).unwrap().contains("Usage: oxploy-agent"));
    }
    let out = agent("--nonsense");
    assert_eq!(out.status.code(), Some(2), "{out:?}");
}
