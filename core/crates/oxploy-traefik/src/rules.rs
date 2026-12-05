//! Reading a router rule back into the route it writes (PRX-021).
//!
//! [`crate::routes::host_rule_for`] writes a host into a rule.
//! [`route_of_rule`] reads the other way: the hosts, the path prefix and the
//! matchers a rule uses, so that a router an existing Traefik holds can be
//! offered as a domain row. A rule is only read as far as a domain row can
//! write it back; anything else is named in [`RuleRoute::unsupported`].

/// The route a router rule writes, as far as a domain row can write it back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuleRoute {
    /// The hosts the rule matches, `*.example.com` for the wildcard regexp
    /// Oxploy writes. Empty when the rule has no host matcher.
    pub hosts: Vec<String>,
    /// The path prefix the rule matches.
    pub path: Option<String>,
    /// The first thing in the rule a domain row cannot write, when there is
    /// one.
    pub unsupported: Option<String>,
}

impl RuleRoute {
    /// A route that writes nothing back, because of `reason`.
    pub fn unsupported(reason: impl Into<String>) -> Self {
        Self { hosts: Vec::new(), path: None, unsupported: Some(reason.into()) }
    }
}

/// Split `rule` on the ` && ` and ` || ` between its matchers. A separator
/// inside a quoted argument or inside the brackets of a matcher is not one.
///
/// The bool says whether an ` || ` was met: a rule that alternates cannot be
/// read as the matchers it combines.
fn matchers_of(rule: &str) -> (Vec<String>, bool) {
    let mut parts = Vec::new();
    let mut current = String::new();
    let mut alternates = false;
    let (mut quoted, mut depth) = (Option::<char>::None, 0usize);
    let chars: Vec<char> = rule.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if let Some(close) = quoted {
            current.push(c);
            if c == close {
                quoted = None;
            }
        } else if matches!(c, '`' | '"') {
            quoted = Some(c);
            current.push(c);
        } else if c == '(' {
            depth += 1;
            current.push(c);
        } else if c == ')' {
            depth = depth.saturating_sub(1);
            current.push(c);
        } else if depth == 0 && c == ' ' && chars.get(i + 3) == Some(&' ') {
            // ` && ` joins matchers; ` || ` alternates them.
            match (chars.get(i + 1), chars.get(i + 2)) {
                (Some('&'), Some('&')) => {}
                (Some('|'), Some('|')) => alternates = true,
                _ => {
                    current.push(c);
                    i += 1;
                    continue;
                }
            }
            parts.push(std::mem::take(&mut current));
            i += 4;
            continue;
        } else {
            current.push(c);
        }
        i += 1;
    }
    parts.push(current);
    (parts, alternates)
}

/// The name and the arguments of one matcher: `Host(`a`, `b`)` gives `Host`
/// and `a` and `b`.
fn arguments_of(matcher: &str) -> Option<(String, Vec<String>)> {
    let open = matcher.find('(')?;
    if !matcher.ends_with(')') {
        return None;
    }
    let name = matcher[..open].trim();
    if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric()) {
        return None;
    }
    let inner = &matcher[open + 1..matcher.len() - 1];
    let mut args = Vec::new();
    let mut current = String::new();
    let mut quoted = Option::<char>::None;
    for c in inner.chars() {
        match quoted {
            Some(close) if c == close => quoted = None,
            None if matches!(c, '`' | '"') => quoted = Some(c),
            None if c == ',' => args.push(std::mem::take(&mut current)),
            Some(_) | None => current.push(c),
        }
    }
    args.push(current);
    let args = args.into_iter().map(|arg| arg.trim().to_owned()).collect();
    Some((name.to_owned(), args))
}

/// The host a `HostRegexp` of the form [`crate::routes::host_rule_for`]
/// writes for a wildcard: `^[^.]+\.example.com$` gives `*.example.com`.
fn wildcard_host(regexp: &str) -> Option<String> {
    regexp
        .strip_prefix("^[^.]+\\.")?
        .strip_suffix('$')
        .filter(|rest| !rest.is_empty() && !rest.contains('\\'))
        .map(|rest| format!("*.{rest}"))
}

/// Read `rule` into the route it writes.
#[must_use]
pub fn route_of_rule(rule: &str) -> RuleRoute {
    let (matchers, alternates) = matchers_of(rule);
    if alternates {
        return RuleRoute::unsupported("it combines matchers with ||, which a domain cannot");
    }
    let mut route = RuleRoute { hosts: Vec::new(), path: None, unsupported: None };
    for matcher in &matchers {
        let Some((name, args)) = arguments_of(matcher) else {
            return RuleRoute::unsupported(format!("'{matcher}' is not a matcher Oxploy can read"));
        };
        let refused =
            |what: &str| RuleRoute::unsupported(format!("it uses the {name} matcher, {what}"));
        match name.as_str() {
            "Host" if !args.is_empty() => route.hosts.extend(args),
            "HostRegexp" if args.len() == 1 => match wildcard_host(&args[0]) {
                Some(host) => route.hosts.push(host),
                None => return refused("whose host is a regular expression a domain cannot write"),
            },
            "PathPrefix" if args.len() == 1 && route.path.is_none() => {
                route.path = Some(args[0].clone());
            }
            _ => return refused("which a domain row cannot write"),
        }
    }
    if route.hosts.is_empty() {
        return RuleRoute::unsupported("it has no host matcher: it matches every host");
    }
    route
}
