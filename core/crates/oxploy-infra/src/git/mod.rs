//! Git module.

pub mod operations;
pub mod patch;

pub use operations::{
    CloneResult, GitAuth, clone_repo, clone_repo_with_branch, commit, current_branch_name,
    list_branches, open_repo, pull, push,
};
pub use patch::{apply_patches, apply_patches_for_compose};
