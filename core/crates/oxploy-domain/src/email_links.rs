//! Rewriting the links of a tracked HTML email.

/// `html` with the target of every `<a href>` replaced by what `rewrite` answers
/// for it. Entities in the old target are decoded first; a target `rewrite`
/// declines is left as written.
pub fn rewrite_links(html: &str, rewrite: impl Fn(&str) -> Option<String>) -> String {
    let mut out = String::with_capacity(html.len());
    let mut rest = html;
    while let Some(start) = rest.find('<') {
        let (before, tag) = rest.split_at(start);
        out.push_str(before);
        let Some(end) = tag_end(tag) else {
            rest = tag;
            break;
        };
        let (tag, after) = tag.split_at(end);
        match href(tag) {
            Some((from, to)) => {
                let target = tag[from..to].trim().replace("&amp;", "&").replace("&#38;", "&");
                match rewrite(&target) {
                    Some(new) => {
                        out.push_str(&tag[..from]);
                        out.push_str(&new.replace('&', "&amp;").replace('"', "%22"));
                        out.push_str(&tag[to..]);
                    }
                    None => out.push_str(tag),
                }
            }
            None => out.push_str(tag),
        }
        rest = after;
    }
    out.push_str(rest);
    out
}

fn tag_end(tag: &str) -> Option<usize> {
    let mut quote = None;
    for (index, byte) in tag.bytes().enumerate().skip(1) {
        match quote {
            Some(open) if byte == open => quote = None,
            None if byte == b'"' || byte == b'\'' => quote = Some(byte),
            None if byte == b'>' => return Some(index + 1),
            _ => {}
        }
    }
    None
}

fn href(tag: &str) -> Option<(usize, usize)> {
    let bytes = tag.as_bytes();
    if !matches!(bytes.get(1), Some(b'a' | b'A'))
        || !bytes.get(2).is_some_and(u8::is_ascii_whitespace)
    {
        return None;
    }
    let mut index = 3;
    while index < bytes.len() {
        match bytes[index] {
            b'"' | b'\'' => {
                let close = tag[index + 1..].find(bytes[index] as char)?;
                index += close + 2;
            }
            _ if bytes[index - 1].is_ascii_whitespace()
                && bytes[index..].len() > 4
                && bytes[index..index + 4].eq_ignore_ascii_case(b"href") =>
            {
                let mut at = index + 4;
                while bytes.get(at).is_some_and(u8::is_ascii_whitespace) {
                    at += 1;
                }
                if bytes.get(at) != Some(&b'=') {
                    index += 4;
                    continue;
                }
                at += 1;
                while bytes.get(at).is_some_and(u8::is_ascii_whitespace) {
                    at += 1;
                }
                let quote = *bytes.get(at).filter(|b| matches!(b, b'"' | b'\''))?;
                let from = at + 1;
                let to = from + tag[from..].find(quote as char)?;
                return Some((from, to));
            }
            _ => index += 1,
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_anchor_targets_are_rewritten() {
        let html = r#"<p title="a > b"><a data-href="x" HREF = 'https://a.test/?x=1&amp;y=2'>go</a>
<link href="https://a.test/style"><abbr href="https://a.test/no">é</abbr><a href="mailto:x@a.test">m</a> 1 < 2"#;
        let out =
            rewrite_links(html, |url| url.starts_with("https://").then(|| format!("T[{url}]&z")));
        assert_eq!(
            out,
            html.replace("https://a.test/?x=1&amp;y=2", "T[https://a.test/?x=1&amp;y=2]&amp;z")
        );
    }
}
