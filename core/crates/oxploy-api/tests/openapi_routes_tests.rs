#![allow(clippy::unwrap_used, clippy::panic)]
//! P16.S01: every route of the router carries an OpenAPI annotation.
//!
//! `axum` cannot list the routes of a `Router`, so this reads the source. Every `.route(...)`
//! call names a path and its handlers; each handler must carry an `#[utoipa::path]` with that
//! method and that path (for a router mounted under a prefix, a path ending in it), and
//! `src/docs.rs` must list the handler. The allow-list names what is still missing, and only
//! shrinks: an entry that matches no route fails too.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

/// Routes without an annotation, each as `METHOD /path` with the reason. Delete an entry
/// when its route is annotated; the list must be empty.
const ALLOW_LIST: &[(&str, &str)] = &[];

const METHODS: [&str; 7] = ["get", "post", "put", "patch", "delete", "head", "options"];

fn src() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src")
}

/// The `.rs` files under `dir`, in a stable order.
fn sources(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut paths: Vec<PathBuf> = entries.map_while(Result::ok).map(|e| e.path()).collect();
    paths.sort();
    for path in paths {
        if path.is_dir() {
            sources(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
}

/// Byte offset just past a comment, string, char, raw string or arrow starting at `i`, when
/// one does.
fn skip(s: &[u8], i: usize) -> Option<usize> {
    let b = s[i];
    let rest = &s[i..];
    if b == b'/' && rest.starts_with(b"//") {
        return Some(rest.iter().position(|&c| c == b'\n').map_or(s.len(), |k| i + k));
    }
    if b == b'/' && rest.starts_with(b"/*") {
        return rest.windows(2).position(|w| w == b"*/").map(|k| i + k + 2);
    }
    if b == b'"' {
        let mut k = i + 1;
        while k < s.len() && s[k] != b'"' {
            if s[k] == b'\\' {
                k += 1;
            }
            k += 1;
        }
        return Some((k + 1).min(s.len()));
    }
    let word_before = i > 0 && (s[i - 1].is_ascii_alphanumeric() || s[i - 1] == b'_');
    if b == b'r' && !word_before && rest.get(1).is_some_and(|c| *c == b'"' || *c == b'#') {
        let hashes = rest[1..].iter().take_while(|&&c| c == b'#').count();
        let mut end = vec![b'"'];
        end.extend(std::iter::repeat_n(b'#', hashes));
        return rest[2 + hashes..]
            .windows(end.len())
            .position(|w| w == end)
            .map(|k| i + 2 + hashes + k + end.len());
    }
    if b == b'\'' {
        if s.get(i + 1) == Some(&b'\\') {
            return s[i + 2..].iter().position(|&c| c == b'\'').map(|k| i + 2 + k + 1);
        }
        if s.get(i + 2) == Some(&b'\'') {
            return Some(i + 3);
        }
        return Some(i + 1);
    }
    (rest.starts_with(b"->") || rest.starts_with(b"=>")).then_some(i + 2)
}

/// Byte offset of the byte that closes the one at `i`, for `(`, `[`, `{` and `<`.
fn closer(s: &[u8], i: usize) -> Option<usize> {
    let pair = |c: u8| match c {
        b'(' => b')',
        b'[' => b']',
        b'{' => b'}',
        _ => b'>',
    };
    let mut stack = vec![pair(s[i])];
    let mut j = i + 1;
    while j < s.len() {
        if let Some(k) = skip(s, j) {
            j = k;
            continue;
        }
        let c = s[j];
        if c == b'(' || c == b'[' || c == b'{' || c == b'<' {
            stack.push(pair(c));
        } else if c == stack.last().copied().unwrap_or(0) {
            stack.pop();
            if stack.is_empty() {
                return Some(j);
            }
        }
        j += 1;
    }
    None
}

/// `s` with its test modules blanked out, at the same offsets.
fn without_tests(s: &str) -> Vec<u8> {
    let b = s.as_bytes();
    let mut out = b.to_vec();
    let mut from = 0usize;
    while let Some(k) = s[from..].find("#[cfg(test)]") {
        let start = from + k;
        let mut j = start + "#[cfg(test)]".len();
        loop {
            while j < b.len() && b[j].is_ascii_whitespace() {
                j += 1;
            }
            if b.get(j) == Some(&b'#') && b.get(j + 1) == Some(&b'[') {
                let Some(end) = closer(b, j + 1) else {
                    break;
                };
                j = end + 1;
                continue;
            }
            break;
        }
        let rest = &s[j.min(s.len())..];
        let header = rest.trim_start_matches("pub").trim_start();
        let header = header.strip_prefix("(crate)").map_or(header, str::trim_start);
        let header = header.strip_prefix("(super)").map_or(header, str::trim_start);
        if header.starts_with("mod ") {
            let Some(open) = rest.find('{') else {
                from = start + 1;
                continue;
            };
            if let Some(end) = closer(b, j + open) {
                out[start..=end].fill(b' ');
                from = end;
            } else {
                from = start + 1;
            }
        } else {
            from = start + 1;
        }
    }
    out
}

/// The module `file` is, as segments from the crate root: `src/routers/tag.rs` is `routers::tag`.
fn file_module(file: &Path) -> Vec<String> {
    let rel = file.strip_prefix(src()).unwrap_or(file);
    let text = rel.to_string_lossy().replace('/', "::");
    let text = text.strip_suffix(".rs").unwrap_or(&text);
    let text = text.strip_suffix("::mod").unwrap_or(text);
    text.split("::").filter(|s| !s.is_empty() && *s != "lib").map(str::to_owned).collect()
}

/// Where `reference` (`module::handler`, `super::module::handler` or `handler`) lives, as seen
/// from `file`: its path from the crate root, and the file it is defined in.
fn resolve(reference: &str, file: &Path) -> Option<(String, PathBuf)> {
    let reference = reference.split("::<").next().unwrap_or(reference);
    let parts: Vec<&str> = reference.split("::").collect();
    let handler = parts.last().copied().unwrap_or(reference);
    let mut relative = file_module(file);
    let mut from_root = Vec::new();
    for segment in &parts[..parts.len().saturating_sub(1)] {
        match *segment {
            "super" => {
                relative.pop();
            }
            "self" => {}
            "crate" => {
                relative.clear();
                from_root.clear();
            }
            other => {
                relative.push((*other).to_owned());
                from_root.push((*other).to_owned());
            }
        }
    }
    let rust = |segments: &[String]| {
        let mut full = String::from("crate::");
        if !segments.is_empty() {
            full.push_str(&segments.join("::"));
            full.push_str("::");
        }
        full + handler
    };
    [
        (rust(&relative), src().join(relative.join("/")).with_extension("rs")),
        (rust(&relative), src().join(relative.join("/")).join("mod.rs")),
        (rust(&from_root), src().join(from_root.join("/")).with_extension("rs")),
        (rust(&from_root), src().join(from_root.join("/")).join("mod.rs")),
    ]
    .into_iter()
    .find(|(_, path)| path.is_file())
}

/// The line of the definition of `fn handler` in `text`, the test modules blanked out.
fn function(text: &[u8], handler: &str) -> Option<usize> {
    let text = std::str::from_utf8(text).ok()?;
    let needle = format!("fn {handler}");
    let mut from = 0usize;
    while let Some(k) = text[from..].find(&needle) {
        let at = from + k;
        let after = text[at + needle.len()..].chars().next()?;
        let prefix = text[..at].lines().next_back().unwrap_or("").trim();
        let starts_item = [
            "",
            "async",
            "pub async",
            "pub(crate) async",
            "pub(super) async",
            "pub",
            "pub(crate)",
            "pub(super)",
        ]
        .contains(&prefix);
        let bare = !(after.is_alphanumeric() || after == '_');
        if starts_item && bare {
            return Some(text[..at].rfind('\n').map_or(0, |k| k + 1));
        }
        from = at + "fn ".len();
    }
    None
}

/// The methods and the path of the `#[utoipa::path]` directly above the line at `line`.
fn annotation(text: &[u8], line: usize) -> Option<(Vec<String>, String)> {
    let before = &text[..line];
    let at = before.windows(15).rposition(|w| w == b"#[utoipa::path(")?;
    let end = closer(text, at + 14)?;
    // The `]` that closes the attribute stands right after the `)` found
    // above, and only whitespace may stand between it and the line of the
    // handler. (The check this replaces asked for the `]` one byte before
    // that line, which no formatted file satisfies: rustfmt puts a newline
    // between `)]` and the handler, so every annotated handler read as
    // unannotated.)
    if text.get(end + 1) != Some(&b']') {
        return None;
    }
    let mut j = end + 2;
    while j < line && text[j].is_ascii_whitespace() {
        j += 1;
    }
    if j != line {
        return None;
    }
    let inner = std::str::from_utf8(&text[at + 15..end]).ok()?;
    let head = inner.trim_start();
    let listed = |list: &str| {
        list.split(')')
            .next()
            .unwrap_or("")
            .split(',')
            .map(str::trim)
            .filter(|m| !m.is_empty())
            .map(str::to_owned)
            .collect()
    };
    let methods: Vec<String> = head
        .strip_prefix("method(")
        .map_or_else(|| vec![head.split([',', ' ', '\n']).next().unwrap_or("").to_owned()], listed);
    let path = inner.split("path = \"").nth(1)?.split('"').next().unwrap_or("").to_owned();
    Some((methods, path))
}

/// Whether the annotation names the route: its method, and its path, or the path of a router
/// the route's own ends in (one mounted under a prefix), or a path `docs.rs` copies it to.
fn mismatch(
    methods: &[String],
    annotated: &str,
    method: &str,
    path: &str,
    docs: &str,
) -> Option<String> {
    if !methods.iter().any(|m| m == method) {
        return Some(format!("does not name the method {method}"));
    }
    let mounted = path != "/" && annotated.len() > path.len() && annotated.ends_with(path);
    let copied = docs.contains(&format!("(\"{annotated}\", \"{path}\","));
    (annotated == path || path == "/" || mounted || copied)
        .then_some(())
        .is_none()
        .then(|| format!("names the path `{annotated}`, not `{path}`"))
}

/// What is wrong with the route `method path` that `file` serves with `reference`.
fn problem(
    method: &str,
    path: &str,
    reference: &str,
    file: &Path,
    docs: &str,
    checked: &mut BTreeSet<String>,
) -> Result<(), String> {
    let Some((full, handler_file)) = resolve(reference, file) else {
        return Err(String::from("its handler is not found"));
    };
    let Ok(source) = fs::read_to_string(handler_file) else {
        return Err(format!("its file is not read for {full}"));
    };
    let text = without_tests(&source);
    let Some(line) = function(&text, full.rsplit("::").next().unwrap_or(reference)) else {
        return Err(format!("the function of {full} is not found"));
    };
    let Some((methods, annotated)) = annotation(&text, line) else {
        return Err(String::from("its handler has no annotation"));
    };
    if checked.insert(full.clone()) {
        if let Some(why) = mismatch(&methods, &annotated, method, path, docs) {
            return Err(format!("is annotated as {} `{annotated}`: {why}", methods.join("/")));
        }
    } else if !methods.iter().any(|m| m == method) {
        return Err(format!("does not name the method {method}"));
    }
    if docs.contains(&format!("{full},")) {
        Ok(())
    } else {
        Err(String::from("is not listed in src/docs.rs"))
    }
}

#[test]
fn openapi_every_route_has_an_annotation() {
    let docs = fs::read_to_string(src().join("docs.rs")).unwrap_or_default();
    let mut files = Vec::new();
    sources(&src(), &mut files);
    let mut checked = BTreeSet::new();
    let mut missing: Vec<String> = Vec::new();
    for file in &files {
        let text = String::from_utf8(without_tests(&fs::read_to_string(file).unwrap_or_default()))
            .unwrap_or_default();
        let b = text.as_bytes();
        let mut from = 0usize;
        while let Some(k) = text[from..].find(".route(") {
            let open = from + k + ".route".len();
            from = open;
            let Some(close) = closer(b, open) else {
                continue;
            };
            let args = &text[open + 1..close];
            let Some(path) = args.trim_start().strip_prefix('"').and_then(|r| r.split('"').next())
            else {
                continue;
            };
            for (method, reference) in handlers(args) {
                let route = format!("{} {path}", method.to_uppercase());
                if ALLOW_LIST.iter().any(|(listed, _)| *listed == route) {
                    continue;
                }
                if let Err(why) = problem(&method, path, &reference, file, &docs, &mut checked) {
                    missing.push(format!("{route} ({reference}) {why}"));
                }
            }
        }
    }

    let listed: Vec<&str> = ALLOW_LIST.iter().map(|(route, _)| *route).collect();
    let stale: Vec<&&str> =
        listed.iter().filter(|route| !missing.iter().any(|m| m.starts_with(**route))).collect();
    assert!(
        missing.is_empty() && stale.is_empty(),
        "routes with no OpenAPI annotation:\n{}\nstale allow-list entries: {stale:?}",
        missing.join("\n")
    );
}

/// The `(method, handler)` pairs of the method routers in the arguments of a `.route` call.
fn handlers(args: &str) -> Vec<(String, String)> {
    let rest = &args[args.find('"').map_or(0, |k| k + 1)..];
    let rest = &rest[rest.find('"').map_or(rest.len(), |k| k + 1)..];
    let b = rest.as_bytes();
    let mut out = Vec::new();
    let mut from = 0usize;
    while let Some(k) = rest[from..].find('(') {
        let open = from + k;
        let word = rest[..open]
            .rsplit(|c: char| !c.is_ascii_alphanumeric() && c != '_')
            .next()
            .unwrap_or("");
        let Some(close) = closer(b, open) else {
            break;
        };
        let handler = rest[open + 1..close].trim().to_owned();
        if METHODS.contains(&word) {
            out.push((word.to_owned(), handler));
        }
        from = close + 1;
    }
    out
}

#[test]
fn openapi_every_response_has_a_description() {
    let document = oxploy_api::docs::openapi_json().unwrap();
    let mut problems = Vec::new();
    for (path, item) in document["paths"].as_object().unwrap() {
        for method in METHODS {
            let Some(operation) = item.get(method).filter(|op| op.is_object()) else {
                continue;
            };
            for (code, response) in operation["responses"].as_object().unwrap() {
                let described = response["description"].as_str().is_some_and(|d| !d.is_empty())
                    || response.as_str().is_some_and(|d| !d.is_empty());
                if !described {
                    problems.push(format!("{method} {path} response {code} has no description"));
                }
            }
        }
    }
    assert!(problems.is_empty(), "responses with no description:\n{}", problems.join("\n"));
}
