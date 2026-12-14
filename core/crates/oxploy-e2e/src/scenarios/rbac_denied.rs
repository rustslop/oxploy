//! A member who may touch one project gets 404 on another (the panel does
//! not confirm another project's existence): its own page,
//! its applications, and their deploys.
//!
//! Nobody is in an organization until they accept an invitation to it, so
//! the member is created, invited and joins before being restricted.
//!
//! Runs since P14.S01 (handler scope checks + the deploy guard).

use futures_util::future::BoxFuture;
use serde_json::json;

use super::steps::{WHOAMI, accepted, image_app, project};
use crate::Failure;
use crate::api::invitation_token;
use crate::env::Env;

/// The member, who is given access to one project only.
const MEMBER: &str = "restricted@example.com";

/// The project the member has access to, and the other one.
const THEIRS: &str = "theirs";
const OTHERS: &str = "not-theirs";

/// An application in the other project.
const HIDDEN: &str = "hidden";

/// The scenario: narrow a member to one project, ask for the other one.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let theirs = project(env, &api, THEIRS).await?;
        let others = project(env, &api, OTHERS).await?;
        let app = image_app(env, &api, &others, HIDDEN, WHOAMI).await?;
        let organization = env.need(
            "organization id",
            api.list_projects()
                .await?
                .data
                .into_iter()
                .find(|project| project.id == theirs)
                .filter(|project| !project.organization_id.is_empty())
                .map(|project| project.organization_id),
        )?;

        env.section("A member with access to one project");
        let response = api.create_user(MEMBER, env.admin_password()).await?;
        accepted("member", &response)?;
        let invitation =
            env.need("invitation", api.invite(&organization, MEMBER, "member").await.ok())?;
        let token = env.need("invitation token", invitation_token(&invitation.invite_url))?;
        let response = api.accept_invitation(token, MEMBER).await?;
        accepted("invitation accepted", &response)?;
        let members = api.members(&organization).await?;
        let member = env.need(
            "member row",
            members
                .into_iter()
                .find(|member| member.email.as_deref() == Some(MEMBER))
                .map(|member| member.id),
        )?;
        let response = api
            .restrict_member_to_projects(&organization, &member, std::slice::from_ref(&theirs))
            .await?;
        env.eq("the member is given access to one project only", &response.code(), &200);
        let restricted =
            env.need("member login cookie", env.login(MEMBER, env.admin_password()).await)?;

        env.section("The other project");
        let response = restricted.get(&format!("projects/{others}")).await?;
        env.eq("another project answers 404", &response.code(), &404);
        let response = restricted.get(&format!("applications/{}", app.id)).await?;
        env.eq("an application of another project answers 404", &response.code(), &404);
        let response =
            restricted.post(&format!("applications/{}/deploy", app.id), json!({})).await?;
        env.eq("deploying an application of another project answers 404", &response.code(), &404);

        env.section("Its own project");
        let response = restricted.get(&format!("projects/{theirs}")).await?;
        env.eq("the project it has access to answers 200", &response.code(), &200);
        let listed: Vec<String> =
            restricted.list_projects().await?.data.into_iter().map(|project| project.id).collect();
        env.is("its project list leaves the other project out", !listed.contains(&others), || {
            format!("{} projects are listed, the other one among them", listed.len())
        });
        Ok(())
    })
}
