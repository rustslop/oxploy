//! Git module.

mod cli;
pub mod operations;
pub mod patch;

pub use operations::{
    CloneOptions, CloneResult, GitAuth, clone_repo, clone_repo_with_branch,
    clone_repo_with_options, clone_repository, commit, current_branch_name, list_branches,
    open_repo, pull, push, update_submodules,
};
pub use patch::{apply_patches, apply_patches_for_compose, list_repo_files, read_repo_file};
