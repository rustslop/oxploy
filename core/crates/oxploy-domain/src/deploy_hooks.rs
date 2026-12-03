//! Pre-deploy and post-deploy command hooks (P05.S08, APP-010): what an
//! application's hook columns must hold, and which of its containers runs a
//! hook. Pure logic with no I/O.

use std::fmt;

const MAX_COMMAND_LEN: usize = 4096;

const MAX_CONTAINER_LEN: usize = 128;

/// A hook value a request cannot store, naming the field.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeployHookValidationError {
    /// Request field name in `snake_case`.
    pub field: &'static str,
    /// What is wrong with the value.
    pub message: String,
}

impl DeployHookValidationError {
    /// Construct a field validation error.
    #[must_use]
    pub fn new(field: &'static str, message: impl Into<String>) -> Self {
        Self { field, message: message.into() }
    }
}

impl fmt::Display for DeployHookValidationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.field, self.message)
    }
}

impl std::error::Error for DeployHookValidationError {}

/// The point of a deploy a hook runs at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HookKind {
    /// Before anything is built or replaced, in a container of the version
    /// that is running now. A failure stops the deploy there, and the old
    /// version is untouched.
    Pre,
    /// Once the new version is ready, in one of its containers. A failure
    /// marks the deployment failed, and the new version stays live.
    Post,
}

impl HookKind {
    /// `Pre-deploy` or `Post-deploy`: the hook as a deploy log names it.
    #[must_use]
    pub const fn title(self) -> &'static str {
        match self {
            Self::Pre => "Pre-deploy",
            Self::Post => "Post-deploy",
        }
    }

    /// Whether the hook runs in a container that was running before this
    /// deploy, rather than in one this deploy started.
    #[must_use]
    pub const fn runs_in_old_container(self) -> bool {
        matches!(self, Self::Pre)
    }
}

/// A hook: a shell command and the container that runs it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeployHook {
    /// When the hook runs.
    pub kind: HookKind,
    /// The shell command, run through `sh -c` inside the container.
    pub command: String,
    /// The container that runs it when the application has several running:
    /// its name, or the start of its name. `None` leaves it at the only one.
    pub container: Option<String>,
}

impl DeployHook {
    /// The hook two of an application's columns describe, or `None` when the
    /// command is unset or blank.
    #[must_use]
    pub fn new(kind: HookKind, command: Option<&str>, container: Option<&str>) -> Option<Self> {
        let command = command.map(str::trim).filter(|command| !command.is_empty())?;
        let container = container.map(str::trim).filter(|name| !name.is_empty()).map(str::to_owned);
        Some(Self { kind, command: command.to_owned(), container })
    }
}

/// Which of an application's four hook columns a value is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HookField {
    /// `pre_deploy_command`.
    PreCommand,
    /// `pre_deploy_container`.
    PreContainer,
    /// `post_deploy_command`.
    PostCommand,
    /// `post_deploy_container`.
    PostContainer,
}

impl HookField {
    /// The request field's name in `snake_case`.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::PreCommand => "pre_deploy_command",
            Self::PreContainer => "pre_deploy_container",
            Self::PostCommand => "post_deploy_command",
            Self::PostContainer => "post_deploy_container",
        }
    }

    /// The column holding the target container of `kind`'s hook.
    #[must_use]
    pub const fn container_of(kind: HookKind) -> Self {
        match kind {
            HookKind::Pre => Self::PreContainer,
            HookKind::Post => Self::PostContainer,
        }
    }

    /// The column holding the command of `kind`'s hook.
    #[must_use]
    pub const fn command_of(kind: HookKind) -> Self {
        match kind {
            HookKind::Pre => Self::PreCommand,
            HookKind::Post => Self::PostCommand,
        }
    }

    const fn is_container(self) -> bool {
        matches!(self, Self::PreContainer | Self::PostContainer)
    }
}

/// Validate the value of a hook column as it is stored: blank means unset.
///
/// # Errors
///
/// A NUL byte, a character the column does not allow, or too long a value.
pub fn validate_hook_value(
    field: HookField,
    raw: &str,
) -> Result<Option<String>, DeployHookValidationError> {
    if field.is_container() { validate_container(field, raw) } else { validate_command(field, raw) }
}

fn validate_command(
    field: HookField,
    raw: &str,
) -> Result<Option<String>, DeployHookValidationError> {
    let name = field.name();
    if raw.contains('\0') {
        return Err(DeployHookValidationError::new(
            field.name(),
            format!("{name} must not contain NUL bytes"),
        ));
    }
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    if trimmed.len() > MAX_COMMAND_LEN {
        return Err(DeployHookValidationError::new(
            field.name(),
            format!("{name} must be at most {MAX_COMMAND_LEN} characters"),
        ));
    }
    Ok(Some(trimmed.to_owned()))
}

fn validate_container(
    field: HookField,
    raw: &str,
) -> Result<Option<String>, DeployHookValidationError> {
    let name = field.name();
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    if trimmed.len() > MAX_CONTAINER_LEN {
        return Err(DeployHookValidationError::new(
            field.name(),
            format!("{name} must be at most {MAX_CONTAINER_LEN} characters"),
        ));
    }
    let well_formed = trimmed.starts_with(|c: char| c.is_ascii_alphanumeric())
        && trimmed.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'));
    if !well_formed {
        return Err(DeployHookValidationError::new(
            field.name(),
            format!(
                "{name} must be a container name, or the start of one: letters, digits, '.', '_' \
                 and '-', starting with a letter or a digit"
            ),
        ));
    }
    Ok(Some(trimmed.to_owned()))
}

/// Refuse a target container that has no command to run in it, an option
/// that would do nothing.
///
/// # Errors
///
/// `container` is set and `command` is not.
pub fn validate_hook_pair(
    kind: HookKind,
    command: Option<&str>,
    container: Option<&str>,
) -> Result<(), DeployHookValidationError> {
    if container.is_some() && command.is_none() {
        let container_field = HookField::container_of(kind).name();
        let command_field = HookField::command_of(kind).name();
        return Err(DeployHookValidationError::new(
            container_field,
            format!(
                "{container_field} names where the {command_field} runs, but that command is empty"
            ),
        ));
    }
    Ok(())
}

/// A running container of an application, as the Docker daemon lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HookContainer {
    /// The container's id.
    pub id: String,
    /// Its name, without the slash the daemon puts in front.
    pub name: String,
}

/// Why a hook has no container to run in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HookTargetError {
    /// No container of the kind the hook runs in is running.
    NoneRunning,
    /// Several are running and the hook does not say which one.
    NotChosen(Vec<String>),
    /// The container the hook names is not among them.
    NotFound {
        /// The name the hook's target gives.
        target: String,
        /// The names of the containers that are running.
        running: Vec<String>,
    },
}

impl fmt::Display for HookTargetError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoneRunning => write!(f, "no container of this application is running"),
            Self::NotChosen(names) => write!(
                f,
                "{} containers of this application are running and no target container says \
                 which one runs the command (running: {})",
                names.len(),
                names.join(", ")
            ),
            Self::NotFound { target, running } => write!(
                f,
                "the target container '{target}' is not running (running: {})",
                running.join(", ")
            ),
        }
    }
}

/// Whether `name` is the container a target names: the same name, or a name
/// that goes on after the target with a `.` or a `-`.
#[must_use]
pub fn is_target_container(name: &str, target: &str) -> bool {
    name == target || name.strip_prefix(target).is_some_and(|rest| rest.starts_with(['.', '-']))
}

/// The one container a hook runs in, out of `running`, in that order. A
/// target picks the first container it names; without one, the hook runs in
/// the only container there is.
///
/// # Errors
///
/// Nothing is running, several are and there is no target, or the target
/// names none of them.
pub fn select_hook_container<'a>(
    running: &'a [HookContainer],
    target: Option<&str>,
) -> Result<&'a HookContainer, HookTargetError> {
    if running.is_empty() {
        return Err(HookTargetError::NoneRunning);
    }
    let names = || running.iter().map(|container| container.name.clone()).collect::<Vec<_>>();
    target.map_or_else(
        || match running {
            [only] => Ok(only),
            _ => Err(HookTargetError::NotChosen(names())),
        },
        |target| {
            running
                .iter()
                .find(|container| is_target_container(&container.name, target))
                .ok_or_else(|| HookTargetError::NotFound {
                    target: target.to_owned(),
                    running: names(),
                })
        },
    )
}
