//! Cloud providers that start an instance for one run of a build
//! (BLD-022, P05.S14).
//!
//! A run of a build that names a cloud builder asks the builder's
//! [`CloudProvider`] to [`start`] an instance, connects to it, builds, and
//! asks the provider to [`terminate`] it however the run ends. The run is
//! `oxploy_jobs::cloud_builder`, which also keeps the record that finds an
//! instance again after the panel restarted. AWS is the one provider
//! ([`aws_ec2::AwsEc2`]); another goes behind the same trait.

pub mod aws_ec2;
mod sigv4;
mod xml;

pub use aws_ec2::AwsEc2;

use std::future::Future;
use std::pin::Pin;

use oxploy_domain::cloud_builder::AwsBuilder;

use crate::error::InfraError;

/// A provider's answer, when it is waited for.
type Answer<'a, T> = Pin<Box<dyn Future<Output = Result<T, InfraError>> + Send + 'a>>;

/// The instance a run asks a [`CloudProvider`] for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InstanceSpec<'a> {
    /// The region the instance is started in.
    pub region: &'a str,
    /// The type of the instance.
    pub instance_type: &'a str,
    /// The image the instance is started from.
    pub ami_id: &'a str,
    /// The subnet the instance is started in.
    pub subnet_id: Option<&'a str>,
    /// The key pair the instance is started with.
    pub key_pair_name: &'a str,
    /// Whether the instance is given a public address.
    pub assign_public_ip: bool,
    /// Whether the public address is the one to connect on.
    pub use_public_ip: bool,
    /// The security groups of the instance.
    pub security_group_ids: &'a [String],
    /// A script the instance runs as it starts.
    pub user_data: Option<&'a str>,
}

impl<'a> From<&'a AwsBuilder> for InstanceSpec<'a> {
    fn from(builder: &'a AwsBuilder) -> Self {
        Self {
            region: builder.region.trim(),
            instance_type: builder.instance_type.trim(),
            ami_id: builder.ami_id.trim(),
            subnet_id: builder.subnet_id.as_deref().map(str::trim).filter(|id| !id.is_empty()),
            key_pair_name: builder.key_pair_name.trim(),
            assign_public_ip: builder.assign_public_ip,
            use_public_ip: builder.use_public_ip,
            security_group_ids: &builder.security_group_ids,
            user_data: builder.user_data.as_deref().map(str::trim).filter(|data| !data.is_empty()),
        }
    }
}

/// What a run asks a [`CloudProvider`] for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StartInstance<'a> {
    /// A token unique to the run's request. Asked again with the same
    /// token, the provider answers with the instance it started the first
    /// time, and says which one that is.
    pub client_token: &'a str,
    /// The instance.
    pub spec: &'a InstanceSpec<'a>,
    /// A name to tag the instance with, so that it can be told from the
    /// other instances of the account.
    pub label: &'a str,
}

/// The instance a provider started.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CloudInstance {
    /// The provider's id of the instance.
    pub id: String,
    /// The address to reach it on.
    pub address: String,
}

/// An instance a run recorded, to be terminated.
///
/// `cloud_instance_id` is `None` when the provider was asked for an
/// instance and never said which it started: a call that failed after the
/// request was granted. The provider then finds the instance by the token
/// the run asked with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LeasedInstance<'a> {
    /// The token the instance was asked with.
    pub client_token: &'a str,
    /// The provider's id of the instance, when it said which it started.
    pub cloud_instance_id: Option<&'a str>,
    /// The instance, which names its region.
    pub spec: &'a InstanceSpec<'a>,
}

/// A cloud that starts an instance for a run and terminates it afterwards.
///
/// The two waits are boxed so that one run can be handed any provider
/// (`dyn CloudProvider`), which is what a test's stand-in for a cloud is.
pub trait CloudProvider: Send + Sync + std::fmt::Debug {
    /// Which cloud, as a builder's type spells it.
    fn name(&self) -> &'static str;

    /// Start an instance, and say its id and the address to reach it on.
    ///
    /// # Errors
    ///
    /// [`InfraError`] when the instance was refused, or was started and
    /// did not say its address in time. In both cases [`Self::terminate`]
    /// is still asked with the same token.
    fn start<'a>(&'a self, request: &'a StartInstance<'a>) -> Answer<'a, CloudInstance>;

    /// Terminate the instance, or say that it is gone already.
    ///
    /// # Errors
    ///
    /// [`InfraError`] when the provider did not confirm that the instance
    /// is on its way out.
    fn terminate<'a>(&'a self, instance: &'a LeasedInstance<'a>) -> Answer<'a, ()>;
}
