//! SAML sign-in against a real Keycloak IdP (P14.S06 / IAM-017).
//!
//! Starts a Keycloak container on the host daemon, creates a realm, a SAML
//! client for this panel's SP and a user through Keycloak's admin REST API,
//! registers the IdP metadata as an Oxploy SSO provider, then drives the
//! SP-initiated flow as a browser would: login start, Keycloak username /
//! password form, SAMLResponse post to the ACS, and a session on the panel.
//! The same response replayed, and a NameID-tampered response against a
//! fresh pending request, must both be refused.

use futures_util::future::BoxFuture;
use serde_json::{Value, json};

use super::steps::accepted;
use crate::Failure;
use crate::env::Env;

const KC_ADMIN_PASSWORD: &str = "keycloak-admin-p14";
const KC_USER: &str = "saml-person@p14.test";
const KC_PASSWORD: &str = "keycloak-user-pass-42";
const REALM: &str = "p14saml";

type HResult<T> = Result<T, Failure>;

fn fail(message: impl Into<String>) -> Failure {
    Failure::new(message.into())
}

/// A manual cookie jar (reqwest here has no cookie feature): calls update it
/// from every `Set-Cookie` and send it back.
#[derive(Default)]
struct Jar {
    cookies: Vec<(String, String)>,
}

impl Jar {
    fn absorb(&mut self, headers: &[(String, String)]) {
        for (name, value) in headers {
            if name != "set-cookie" {
                continue;
            }
            let pair = value.split(';').next().unwrap_or("");
            if let Some((k, v)) = pair.split_once('=') {
                let k = k.trim().to_owned();
                self.cookies.retain(|(existing, _)| existing != &k);
                if !v.trim().is_empty() {
                    self.cookies.push((k, v.trim().to_owned()));
                }
            }
        }
    }

    fn header(&self) -> Option<String> {
        (!self.cookies.is_empty()).then(|| {
            self.cookies.iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join("; ")
        })
    }
}

struct Reply {
    status: u16,
    headers: Vec<(String, String)>,
    body: String,
}

async fn send(
    http: &reqwest::Client,
    jar: &mut Jar,
    method: reqwest::Method,
    url: &str,
    form: Option<&[(String, String)]>,
    bearer: Option<&str>,
) -> HResult<Reply> {
    let mut request = http.request(method, url);
    if let Some(cookie) = jar.header() {
        request = request.header(reqwest::header::COOKIE, cookie);
    }
    if let Some(token) = bearer {
        request = request.header(reqwest::header::AUTHORIZATION, format!("Bearer {token}"));
    }
    if let Some(fields) = form {
        request = request.form(fields);
    }
    let response = request.send().await.map_err(|e| fail(format!("{url}: {e}")))?;
    let status = response.status().as_u16();
    let headers: Vec<(String, String)> = response
        .headers()
        .iter()
        .map(|(k, v)| (k.as_str().to_owned(), v.to_str().unwrap_or("").to_owned()))
        .collect();
    jar.absorb(&headers);
    let body = response.text().await.map_err(|e| fail(format!("{url}: {e}")))?;
    Ok(Reply { status, headers, body })
}

fn location(reply: &Reply) -> Option<String> {
    reply.headers.iter().find(|(k, _)| k == "location").map(|(_, v)| v.clone())
}

/// Follow redirects manually so cookies set on each hop are kept.
async fn follow(
    http: &reqwest::Client,
    jar: &mut Jar,
    method: reqwest::Method,
    url: &str,
    form: Option<&[(String, String)]>,
) -> HResult<Reply> {
    let mut current_url = url.to_owned();
    let mut current_method = method;
    let mut current_form: Option<Vec<(String, String)>> = form.map(|fields| fields.to_vec());
    for _ in 0..10 {
        let reply =
            send(http, jar, current_method.clone(), &current_url, current_form.as_deref(), None)
                .await?;
        if !(300..400).contains(&reply.status) {
            return Ok(reply);
        }
        let next = location(&reply)
            .ok_or_else(|| fail(format!("redirect without Location from {current_url}")))?;
        current_url = reqwest::Url::parse(&current_url)
            .map_err(|e| fail(e.to_string()))?
            .join(&next)
            .map_err(|e| fail(e.to_string()))?
            .to_string();
        current_method = reqwest::Method::GET;
        current_form = None;
    }
    Err(fail("too many redirects"))
}

fn attr(tag: &str, name: &str) -> Option<String> {
    let needle = format!("{name}=\"");
    let start = tag.find(&needle)? + needle.len();
    let rest = &tag[start..];
    let end = rest.find('"')?;
    Some(rest[..end].replace("&amp;", "&"))
}

/// Every `<input>` of a page as (name, value), hidden or not.
fn inputs(html: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut rest = html;
    while let Some(open) = rest.find("<input") {
        let tag_and_rest = &rest[open..];
        let Some(close) = tag_and_rest.find('>') else { break };
        let tag = &tag_and_rest[..close];
        if let (Some(name), value) = (attr(tag, "name"), attr(tag, "value")) {
            out.push((name, value.unwrap_or_default()));
        }
        rest = &tag_and_rest[close + 1..];
    }
    out
}

fn input_value(html: &str, name: &str) -> Option<String> {
    inputs(html).into_iter().find(|(n, _)| n == name).map(|(_, v)| v)
}

fn form_action(html: &str) -> Option<String> {
    let mut rest = html;
    while let Some(open) = rest.find("<form") {
        let tag_and_rest = &rest[open..];
        let close = tag_and_rest.find('>')?;
        let tag = &tag_and_rest[..close];
        if let Some(action) = attr(tag, "action") {
            return Some(action);
        }
        rest = &tag_and_rest[close + 1..];
    }
    None
}

/// POST a JSON document with a bearer token; answers the status.
async fn kc_json(
    http: &reqwest::Client,
    jar: &Jar,
    method: reqwest::Method,
    url: &str,
    token: &str,
    body: &Value,
) -> HResult<u16> {
    let mut request = http.request(method, url).bearer_auth(token).json(body);
    if let Some(cookie) = jar.header() {
        request = request.header(reqwest::header::COOKIE, cookie);
    }
    let response = request.send().await.map_err(|e| fail(format!("{url}: {e}")))?;
    let status = response.status().as_u16();
    let _ = response.text().await;
    Ok(status)
}

/// Drive Keycloak's browser flow from the SP's redirect URL to the
/// SAMLResponse form; answers (SAMLResponse, RelayState).
async fn kc_saml_response(
    http: &reqwest::Client,
    jar: &mut Jar,
    start_url: &str,
) -> HResult<(String, String)> {
    // Keycloak's browser flow may take one step (username+password) or two
    // (identifier, then password); drive it form by form until the
    // SAMLResponse auto-post form appears.
    let mut page = follow(http, jar, reqwest::Method::GET, start_url, None).await?;
    for _ in 0..4 {
        if let Some(response) = input_value(&page.body, "SAMLResponse") {
            let relay = input_value(&page.body, "RelayState").unwrap_or_default();
            return Ok((response, relay));
        }
        let Some(action) = form_action(&page.body) else {
            return Err(fail(format!(
                "Keycloak page has no form (status {}): ...{}...",
                page.status,
                visible_snippet(&page.body)
            )));
        };
        let mut fields = inputs(&page.body);
        let has_password = fields.iter().any(|(n, _)| n == "password");
        let has_identifier = fields.iter().any(|(n, _)| n == "username" || n == "email");
        if !has_password && !has_identifier {
            return Err(fail(format!(
                "Keycloak form has no credentials field (status {}): ...{}...",
                page.status,
                visible_snippet(&page.body)
            )));
        }
        for field in &mut fields {
            match field.0.as_str() {
                "username" | "email" => {
                    field.1.clear();
                    field.1.push_str(KC_USER);
                }
                "password" => {
                    field.1.clear();
                    field.1.push_str(KC_PASSWORD);
                }
                _ => {}
            }
        }
        if has_identifier && !fields.iter().any(|(n, _)| n == "username") {
            fields.push(("username".to_owned(), KC_USER.to_owned()));
        }
        if has_identifier && !fields.iter().any(|(n, _)| n == "email") {
            fields.push(("email".to_owned(), KC_USER.to_owned()));
        }
        if has_password && !fields.iter().any(|(n, _)| n == "password") {
            fields.push(("password".to_owned(), KC_PASSWORD.to_owned()));
        }
        let action_url = reqwest::Url::parse(start_url)
            .map_err(|e| fail(e.to_string()))?
            .join(&action)
            .map_err(|e| fail(e.to_string()))?
            .to_string();
        page = follow(http, jar, reqwest::Method::POST, &action_url, Some(&fields)).await?;
    }
    Err(fail(format!(
        "no SAMLResponse after Keycloak login steps (status {}): ...{}...",
        page.status,
        visible_snippet(&page.body)
    )))
}

/// The page's visible text (scripts and styles dropped, tags stripped,
/// whitespace collapsed) around its first failure word.
fn visible_snippet(body: &str) -> String {
    let mut text = String::with_capacity(body.len());
    let mut rest = body;
    while let Some(open) = rest.find('<') {
        let tag_and_rest = &rest[open..];
        let lower = tag_and_rest.to_lowercase();
        if lower.starts_with("<script") || lower.starts_with("<style") {
            let closer = if lower.starts_with("<script") { "</script>" } else { "</style>" };
            match lower.find(closer) {
                Some(end) => {
                    rest = &tag_and_rest[end + closer.len()..];
                    continue;
                }
                None => break,
            }
        }
        text.push_str(&rest[..open]);
        text.push(' ');
        match tag_and_rest.find('>') {
            Some(close) => rest = &tag_and_rest[close + 1..],
            None => break,
        }
    }
    let text: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let lower = text.to_lowercase();
    let at = ["invalid", "error", "required", "disabled"]
        .iter()
        .filter_map(|needle| lower.find(needle))
        .min()
        .unwrap_or(0);
    text[at.saturating_sub(80)..(at + 320).min(text.len())].to_owned()
}

/// POST to the ACS, backing off on the auth rate limiter (429): the
/// success, replay and tamper posts land within a second of each other.
async fn acs_post(
    http: &reqwest::Client,
    jar: &mut Jar,
    url: &str,
    saml_response: &str,
    relay: &str,
) -> HResult<Reply> {
    for _ in 0..15 {
        let reply = send(
            http,
            jar,
            reqwest::Method::POST,
            url,
            Some(&[
                ("SAMLResponse".to_owned(), saml_response.to_owned()),
                ("RelayState".to_owned(), relay.to_owned()),
            ]),
            None,
        )
        .await?;
        if reply.status != 429 {
            return Ok(reply);
        }
        tokio::time::sleep(std::time::Duration::from_secs(2)).await;
    }
    Err(fail("ACS still rate-limited after backoff"))
}

async fn start_login(http: &reqwest::Client, jar: &mut Jar, api_base: &str) -> HResult<Value> {
    let url = format!("{api_base}sso/keycloak/login");
    let reply = send(http, jar, reqwest::Method::GET, &url, None, None).await?;
    if reply.status != 200 {
        return Err(fail(format!("saml login did not start: {} {}", reply.status, reply.body)));
    }
    serde_json::from_str(&reply.body).map_err(|e| fail(e.to_string()))
}

/// The scenario: a real Keycloak IdP signs this panel's user in.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let http = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(std::time::Duration::from_secs(180))
            .build()
            .map_err(|e| fail(e.to_string()))?;
        let mut kc_jar = Jar::default();
        let mut ox_jar = Jar::default();

        env.section("Keycloak up");
        let kc = env.start_keycloak().await?;
        let token_reply = send(
            &http,
            &mut kc_jar,
            reqwest::Method::POST,
            &format!("{kc}/realms/master/protocol/openid-connect/token"),
            Some(&[
                ("grant_type".to_owned(), "password".to_owned()),
                ("client_id".to_owned(), "admin-cli".to_owned()),
                ("username".to_owned(), "admin".to_owned()),
                ("password".to_owned(), KC_ADMIN_PASSWORD.to_owned()),
            ]),
            None,
        )
        .await?;
        let token_json: Value =
            serde_json::from_str(&token_reply.body).map_err(|e| fail(e.to_string()))?;
        let admin_token = env
            .need("keycloak admin token", token_json["access_token"].as_str().map(str::to_owned))?;

        let status = kc_json(
            &http,
            &kc_jar,
            reqwest::Method::POST,
            &format!("{kc}/admin/realms"),
            &admin_token,
            &json!({ "realm": REALM, "enabled": true }),
        )
        .await?;
        env.eq("realm created", &status, &201);

        // Keycloak serves the IdP entity descriptor at /descriptor (the
        // /config path 404s on 26.x, found on CI 2026-12-14); accept either.
        let mut metadata = send(
            &http,
            &mut kc_jar,
            reqwest::Method::GET,
            &format!("{kc}/realms/{REALM}/protocol/saml/descriptor"),
            None,
            None,
        )
        .await?;
        if metadata.status != 200 {
            metadata = send(
                &http,
                &mut kc_jar,
                reqwest::Method::GET,
                &format!("{kc}/realms/{REALM}/protocol/saml/config"),
                None,
                None,
            )
            .await?;
        }
        env.eq("idp metadata served", &metadata.status, &200);
        // Keycloak's descriptor advertises WantAuthnRequestsSigned=true,
        // which our SP refuses to start against unsigned requests
        // (ERR_METADATA_CONFLICT_REQUEST_SIGNED_FLAG, CI 2026-12-14).
        // Keycloak accepts unsigned AuthnRequests by default, so the
        // registration uses the flag as false.
        let metadata_body = metadata
            .body
            .replace("WantAuthnRequestsSigned=\"true\"", "WantAuthnRequestsSigned=\"false\"");
        let issuer = metadata
            .body
            .split("entityID=\"")
            .nth(1)
            .and_then(|rest| rest.split('"').next())
            .map(str::to_owned)
            .ok_or_else(|| fail("IdP metadata carries no entityID"))?;

        env.section("Oxploy trusts the IdP");
        let created = api
            .post(
                "sso/providers",
                json!({
                    "provider_id": "keycloak",
                    "issuer": issuer,
                    "domain": "p14.test",
                    "saml": { "idp_metadata_xml": metadata_body },
                }),
            )
            .await?;
        accepted("sso provider created", &created)?;

        let sp_metadata = api.get("sso/keycloak/metadata").await?;
        accepted("sp metadata served", &sp_metadata)?;
        let sp_xml = sp_metadata.body.clone();
        let sp_entity = sp_xml
            .split("entityID=\"")
            .nth(1)
            .and_then(|rest| rest.split('"').next())
            .map(str::to_owned)
            .ok_or_else(|| fail("SP metadata carries no entityID"))?;
        let acs = sp_xml
            .split("Location=\"")
            .filter_map(|rest| rest.split('"').next())
            .find(|loc| loc.contains("/sso/keycloak/acs"))
            .map(str::to_owned)
            .ok_or_else(|| fail("SP metadata carries no ACS Location"))?;

        let status = kc_json(
            &http,
            &kc_jar,
            reqwest::Method::POST,
            &format!("{kc}/admin/realms/{REALM}/clients"),
            &admin_token,
            &json!({
                "clientId": sp_entity,
                "protocol": "saml",
                "enabled": true,
                "redirectUris": [acs],
                "attributes": {
                    "saml.assertion.consumer.url.post": acs,
                    "saml.force.post.binding": "true",
                    "saml.server.signature": "true",
                    "saml_force_name_id": "false",
                    "saml.name.id.format": "email",
                    "saml.client.signature": "false",
                    "saml.force.name.id.format": "true",
                },
            }),
        )
        .await?;
        env.eq("saml client created", &status, &201);

        let status = kc_json(
            &http,
            &kc_jar,
            reqwest::Method::POST,
            &format!("{kc}/admin/realms/{REALM}/users"),
            &admin_token,
            &json!({
                "username": KC_USER,
                "email": KC_USER,
                // Keycloak 26 requires first/last name at first login
                // (UPDATE_PROFILE), which blocks the SAML response.
                "firstName": "Saml",
                "lastName": "Person",
                "enabled": true,
                "emailVerified": true,
                "credentials": [{ "type": "password", "value": KC_PASSWORD, "temporary": false }],
            }),
        )
        .await?;
        env.eq("keycloak user created", &status, &201);

        env.section("Sign in through Keycloak");
        let login_json = start_login(&http, &mut ox_jar, &env.api_base()).await?;
        let redirect_url =
            env.need("idp redirect url", login_json["redirect_url"].as_str().map(str::to_owned))?;
        let (saml_response, relay) = kc_saml_response(&http, &mut kc_jar, &redirect_url).await?;

        let acs_url = format!("{}sso/keycloak/acs", env.api_base());
        let posted = acs_post(&http, &mut ox_jar, &acs_url, &saml_response, &relay).await?;
        env.eq("the ACS accepts the Keycloak assertion", &posted.status, &200);

        let me = send(
            &http,
            &mut ox_jar,
            reqwest::Method::GET,
            &format!("{}users/me", env.api_base()),
            None,
            None,
        )
        .await?;
        env.eq("the panel session works", &me.status, &200);
        env.is("the signed-in user is the Keycloak user", me.body.contains(KC_USER), || {
            me.body.clone()
        });

        env.section("Refused copies");
        let replay_reply = acs_post(&http, &mut ox_jar, &acs_url, &saml_response, &relay).await?;
        env.eq("the same response again is refused (replay)", &replay_reply.status, &400);

        let second_login_json = start_login(&http, &mut ox_jar, &env.api_base()).await?;
        let redirect2 = env.need(
            "second idp redirect",
            second_login_json["redirect_url"].as_str().map(str::to_owned),
        )?;
        let (response2, relay2) = kc_saml_response(&http, &mut kc_jar, &redirect2).await?;
        let xml = {
            use base64::Engine as _;
            let bytes = base64::engine::general_purpose::STANDARD
                .decode(&response2)
                .map_err(|e| fail(e.to_string()))?;
            String::from_utf8_lossy(&bytes).replace(KC_USER, "attacker@p14.test")
        };
        let tampered = {
            use base64::Engine as _;
            base64::engine::general_purpose::STANDARD.encode(xml.as_bytes())
        };
        let forged = acs_post(&http, &mut ox_jar, &acs_url, &tampered, &relay2).await?;
        env.eq("a tampered assertion is refused", &forged.status, &400);
        Ok(())
    })
}
