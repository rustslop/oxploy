//! Git module.

mod cli;
pub mod contain;
pub mod operations;
pub mod patch;

pub use operations::{
    CloneOptions, CloneResult, GitAuth, clone_repo, clone_repo_with_branch,
    clone_repo_with_options, clone_repository, commit, current_branch_name, list_branches,
    open_repo, pull, push, same_http_host, update_submodules,
};
pub use patch::{
    PatchEntityKind, RepoDirectoryEntry, apply_patches, apply_patches_for_compose,
    contain_repo_dir_path, contain_repo_file_path, list_repo_directory, list_repo_files,
    normalize_patch_file_path, normalize_repo_dir_path, patch_repo_code_dir, patch_repo_entity_dir,
    patch_repos_root, read_repo_file, read_repo_file_contained,
};
