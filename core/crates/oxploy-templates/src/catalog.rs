//! The one template catalog: the templates bundled with the binary, and the
//! listing that merges them with the remote registry.
//!
//! Two template formats go through one listing, and every entry says which it
//! is ([`TemplateFormat`]):
//!
//! * `magic-compose`: a raw compose file whose `SERVICE_*` variables
//!   [`crate::magic`] fills in. The Coolify service catalog is vendored under
//!   `catalog/` and embedded here (see `catalog/README.md` for its origin and
//!   license), so it needs no network.
//! * `blueprint`: a `template.toml` and a `docker-compose.yml` that the remote
//!   registry serves ([`crate::registry`]).
//!
//! This module holds no I/O beyond the embedded file: [`bundled`] decodes it
//! once, and [`filter`] and [`suggest`] are the search, and the ranking of a
//! prompt, over any list of [`CatalogEntry`]. The remote list and its disk
//! cache live in [`crate::registry`].
//!
//! The catalog of Pier is licensed under the AGPL and is not used.

use std::collections::{BTreeMap, HashSet};
use std::sync::OnceLock;

use base64::{Engine, engine::general_purpose::STANDARD as BASE64_STANDARD};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::registry::TemplateMetadata;

/// The service catalog embedded in the binary (`catalog/coolify-service-templates.json`).
pub const BUNDLED_TEMPLATES_JSON: &str = include_str!("../catalog/coolify-service-templates.json");

/// Which of the two template formats an entry is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "kebab-case")]
pub enum TemplateFormat {
    /// A `template.toml` and a `docker-compose.yml` served by the remote registry.
    Blueprint,
    /// A raw compose file whose `SERVICE_*` variables are filled in at deploy.
    MagicCompose,
}

impl TemplateFormat {
    /// The name the listing and the query parameters carry.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Blueprint => "blueprint",
            Self::MagicCompose => "magic-compose",
        }
    }
}

/// Outbound links of a catalog entry.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct CatalogLinks {
    /// Source repository.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub github: Option<String>,
    /// Website.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub website: Option<String>,
    /// Documentation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub docs: Option<String>,
}

/// One template as the listing shows it, whatever format it is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct CatalogEntry {
    /// Which of the two template formats this entry is.
    pub format: TemplateFormat,
    /// Id, unique inside its format: a slug.
    pub id: String,
    /// Human-readable name.
    pub name: String,
    /// Short description.
    pub description: String,
    /// Template version, where the format has one.
    pub version: Option<String>,
    /// Logo file name: inside the catalog for a bundled template, inside the
    /// blueprint directory for a registry one.
    pub logo: String,
    /// Outbound links.
    pub links: CatalogLinks,
    /// Tags used for search and filtering.
    pub tags: Vec<String>,
    /// Category, where the template declares one.
    pub category: Option<String>,
}

/// A template of the embedded catalog.
#[derive(Debug, Clone)]
pub struct BundledTemplate {
    /// What the listing shows.
    pub entry: CatalogEntry,
    /// The compose file, decoded.
    pub compose: String,
    /// The port the template declares, where it declares one.
    pub port: Option<u16>,
}

/// One entry of the embedded file, before its compose is decoded.
#[derive(Debug, Deserialize)]
struct RawBundledTemplate {
    documentation: String,
    slogan: String,
    compose: String,
    #[serde(default)]
    tags: Option<Vec<String>>,
    #[serde(default)]
    category: Option<String>,
    logo: String,
    #[serde(default)]
    port: Option<serde_json::Value>,
}

/// The filters of a catalog search. Every field is optional; an empty or
/// blank string counts as absent.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CatalogQuery {
    /// Free text, matched against the id, the name, the description and the
    /// tags. Every word of it must match.
    pub search: Option<String>,
    /// Only templates of this category.
    pub category: Option<String>,
    /// Only templates carrying this tag.
    pub tag: Option<String>,
    /// Only templates of this format.
    pub format: Option<TemplateFormat>,
}

static BUNDLED: OnceLock<Vec<BundledTemplate>> = OnceLock::new();

/// The embedded catalog, decoded once and in slug order.
///
/// A file that fails to decode logs an error and lists nothing; the pinned
/// file is checked by the catalog test, so that is a broken build and not a
/// state an install can reach.
#[must_use]
pub fn bundled() -> &'static [BundledTemplate] {
    BUNDLED.get_or_init(|| match decode(BUNDLED_TEMPLATES_JSON) {
        Ok(templates) => templates,
        Err(e) => {
            tracing::error!(error = %e, "the embedded template catalog does not decode");
            Vec::new()
        }
    })
}

/// The embedded template with this id.
#[must_use]
pub fn find_bundled(id: &str) -> Option<&'static BundledTemplate> {
    bundled().iter().find(|t| t.entry.id == id)
}

/// The listing entry of a registry template.
#[must_use]
pub fn blueprint_entry(metadata: &TemplateMetadata) -> CatalogEntry {
    CatalogEntry {
        format: TemplateFormat::Blueprint,
        id: metadata.id.clone(),
        name: metadata.name.clone(),
        description: metadata.description.clone(),
        version: Some(metadata.version.clone()),
        logo: metadata.logo.clone(),
        links: CatalogLinks {
            github: Some(metadata.links.github.clone()),
            website: metadata.links.website.clone(),
            docs: metadata.links.docs.clone(),
        },
        tags: metadata.tags.clone(),
        category: None,
    }
}

/// Drop every entry whose id an entry of the same format earlier in the
/// list already carries.
///
/// The argument is in priority order: the first occurrence wins.
#[must_use]
pub fn dedupe(entries: Vec<CatalogEntry>) -> Vec<CatalogEntry> {
    let mut seen = HashSet::with_capacity(entries.len());
    entries.into_iter().filter(|entry| seen.insert((entry.format, entry.id.clone()))).collect()
}

/// The entries that pass every filter of the query, in the order given.
#[must_use]
pub fn filter<'a>(entries: &'a [CatalogEntry], query: &CatalogQuery) -> Vec<&'a CatalogEntry> {
    entries.iter().filter(|entry| matches(entry, query)).collect()
}

/// The entry with this id: the first of the list when no format narrows it,
/// so an id both formats carry resolves to whichever the caller listed first.
#[must_use]
pub fn pick<'a>(
    entries: &'a [CatalogEntry],
    id: &str,
    format: Option<TemplateFormat>,
) -> Option<&'a CatalogEntry> {
    entries
        .iter()
        .find(|entry| entry.id == id && format.is_none_or(|format| entry.format == format))
}

/// A catalog entry a prompt named, and how well it matched.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Suggestion<'a> {
    /// The entry that matched.
    pub entry: &'a CatalogEntry,
    /// How many words of the prompt the entry carries.
    pub score: usize,
}

/// The entries a prompt names, best first and at most `limit` of them.
///
/// Every word of the prompt longer than two characters is a term. An entry
/// matches when its id, name, description or tags carries a term, in either
/// case, and its score is the number of terms it carries; an entry carrying
/// none is not suggested. Entries with one score keep the order of the list,
/// so the list's own priority decides between equals.
#[must_use]
pub fn suggest<'a>(entries: &'a [CatalogEntry], prompt: &str, limit: usize) -> Vec<Suggestion<'a>> {
    let terms: Vec<String> =
        prompt.split_whitespace().filter(|word| word.len() > 2).map(str::to_lowercase).collect();
    let mut suggestions: Vec<Suggestion<'a>> = entries
        .iter()
        .filter_map(|entry| {
            let haystack = haystack(entry);
            let score = terms.iter().filter(|term| haystack.contains(term.as_str())).count();
            (score > 0).then_some(Suggestion { entry, score })
        })
        .collect();
    suggestions.sort_by_key(|suggestion| std::cmp::Reverse(suggestion.score));
    suggestions.truncate(limit);
    suggestions
}

/// The port a bundled entry declares. Upstream writes it as a string
/// (`"3001"`, and for a template with several ports `"80, 2112"`), so
/// it is read as text and the first port taken; an unreadable value
/// declares none rather than losing the whole catalog.
fn parse_port(value: Option<&serde_json::Value>) -> Option<u16> {
    match value {
        Some(serde_json::Value::Number(number)) => {
            number.as_u64().and_then(|n| u16::try_from(n).ok())
        }
        Some(serde_json::Value::String(text)) => {
            text.split(',').next()?.trim().parse::<u16>().ok().filter(|port| *port > 0)
        }
        _ => None,
    }
}

fn decode(json: &str) -> Result<Vec<BundledTemplate>, String> {
    let raw: BTreeMap<String, RawBundledTemplate> =
        serde_json::from_str(json).map_err(|e| format!("invalid catalog JSON: {e}"))?;
    raw.into_iter()
        .map(|(id, raw)| {
            let compose = BASE64_STANDARD
                .decode(raw.compose.as_bytes())
                .map_err(|e| format!("{id}: compose is not base64: {e}"))?;
            let compose =
                String::from_utf8(compose).map_err(|_| format!("{id}: compose is not UTF-8"))?;
            let documentation = without_tracking(&raw.documentation);
            Ok(BundledTemplate {
                entry: CatalogEntry {
                    format: TemplateFormat::MagicCompose,
                    name: title(&id),
                    id,
                    description: raw.slogan,
                    version: None,
                    logo: raw.logo,
                    links: CatalogLinks { docs: Some(documentation), ..Default::default() },
                    tags: raw.tags.unwrap_or_default(),
                    category: raw.category,
                },
                compose,
                port: parse_port(raw.port.as_ref()),
            })
        })
        .collect()
}

/// A documentation link without the tracking parameter the upstream
/// generator appends to it, which names the upstream site and not this
/// install.
fn without_tracking(url: &str) -> String {
    url.split_once("?utm_source=").map_or(url, |(head, _)| head).to_owned()
}

/// The upstream catalog shows a template under its slug, turned into a title.
fn title(slug: &str) -> String {
    slug.split(['-', '_'])
        .map(|word| {
            let mut chars = word.chars();
            chars.next().map_or_else(String::new, |first| {
                first.to_uppercase().collect::<String>() + chars.as_str()
            })
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn matches(entry: &CatalogEntry, query: &CatalogQuery) -> bool {
    if let Some(format) = query.format
        && entry.format != format
    {
        return false;
    }
    if let Some(category) = blank_as_none(query.category.as_deref())
        && !lists(entry.category.as_deref(), category)
    {
        return false;
    }
    if let Some(tag) = blank_as_none(query.tag.as_deref())
        && !entry.tags.iter().any(|candidate| candidate.eq_ignore_ascii_case(tag))
    {
        return false;
    }
    let search = blank_as_none(query.search.as_deref()).map(str::to_lowercase);
    if let Some(search) = search {
        let haystack = haystack(entry);
        if !search.split_whitespace().all(|term| haystack.contains(term)) {
            return false;
        }
    }
    true
}

/// Everything a search or a prompt is matched against, in one case.
fn haystack(entry: &CatalogEntry) -> String {
    format!("{} {} {} {}", entry.id, entry.name, entry.description, entry.tags.join(" "))
        .to_lowercase()
}

/// A trimmed, non-empty value, else `None`.
fn blank_as_none(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|value| !value.is_empty())
}

/// Whether a category field names this category. One upstream entry writes
/// several categories separated by commas, so the field is read as a list.
fn lists(field: Option<&str>, category: &str) -> bool {
    field.is_some_and(|field| {
        field.split(',').any(|candidate| candidate.trim().eq_ignore_ascii_case(category))
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    /// P17b: one entry whose port is written differently must not empty the
    /// whole bundled catalog; the vendored meilisearch entry is the canary.
    #[test]
    fn the_bundled_catalog_decodes_and_carries_meilisearch() {
        let all = bundled();
        assert!(all.len() > 300, "bundled templates: {}", all.len());
        let meilisearch = find_bundled("meilisearch").expect("meilisearch is bundled");
        assert_eq!(meilisearch.port, Some(7700));
        assert!(meilisearch.compose.contains("meilisearch"), "its compose is decoded");
    }

    #[test]
    fn every_magic_variable_of_the_catalog_resolves() {
        use crate::magic::{MagicContext, resolve, scan_compose};

        let references = regex::Regex::new(
            r"\$\{?(SERVICE_(?:FQDN|URL|PASSWORD|PASSWORDWITHSYMBOLS|BASE64|REALBASE64|HEX|USER|LOWERCASEUSER|SUPABASEANON|SUPABASESERVICE)_[A-Za-z0-9_]+)",
        )
        .unwrap();
        let mut unresolved = std::collections::BTreeSet::new();
        for template in bundled() {
            let scan = scan_compose(&template.compose).expect(&template.entry.id);
            let ctx = MagicContext { app_name: "app", server_ip: "203.0.113.7" };
            let resolved = resolve(&scan, &ctx, &std::collections::HashMap::new());
            for variable in &scan.variables {
                assert!(
                    resolved.env.iter().any(|row| row.key == variable.key && !row.value.is_empty()),
                    "template {}: {} has no value",
                    template.entry.id,
                    variable.key
                );
            }
            for found in references.captures_iter(&template.compose) {
                if !resolved.env.iter().any(|row| row.key == found[1]) {
                    unresolved.insert(format!("{}: {}", template.entry.id, &found[1]));
                }
            }
        }
        assert_eq!(unresolved.into_iter().collect::<Vec<_>>(), Vec::<String>::new());
    }

    #[test]
    fn catalog_parses_all() {
        let all = bundled();
        assert_eq!(all.len(), 376);
        for template in all {
            let parsed = serde_yaml::from_str::<serde_yaml::Value>(&template.compose);
            assert!(
                parsed.is_ok(),
                "template {} does not parse: {:?}",
                template.entry.id,
                parsed.as_ref().err()
            );
            let document = parsed.unwrap_or_default();
            assert!(
                document
                    .get("services")
                    .is_some_and(|s| s.as_mapping().is_some_and(|m| !m.is_empty())),
                "template {} has no services",
                template.entry.id
            );
            assert_eq!(template.entry.format, TemplateFormat::MagicCompose);
        }
    }

    #[test]
    fn catalog_filter_searches_and_tags_without_a_network() {
        let entries: Vec<CatalogEntry> = bundled().iter().map(|t| t.entry.clone()).collect();
        let found = filter(
            &entries,
            &CatalogQuery { search: Some("uptime kuma".to_owned()), ..Default::default() },
        );
        assert!(found.iter().any(|e| e.id == "uptime-kuma"), "search missed uptime-kuma");
        let only_magic = filter(
            &entries,
            &CatalogQuery { format: Some(TemplateFormat::MagicCompose), ..Default::default() },
        );
        assert_eq!(only_magic.len(), 376);
        // A category nothing declares filters everything out rather than matching all.
        let by_category = filter(
            &entries,
            &CatalogQuery { category: Some("no-such-category".to_owned()), ..Default::default() },
        );
        assert!(
            matches!(by_category.as_slice(), []),
            "a category nothing declares matches nothing"
        );
    }
}
