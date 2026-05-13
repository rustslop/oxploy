//! Git module.

pub mod operations;

pub use operations::{
    CloneResult, GitAuth, clone_repo, clone_repo_with_branch, commit, current_branch_name,
    list_branches, open_repo, pull, push,
};
