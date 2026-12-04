//! A small reader for the XML that EC2 answers with.
//!
//! An EC2 answer is elements with a name, text and children, and no
//! attribute that matters here. [`parse`] reads one into a tree of [`Node`]s,
//! and a [`Node`] is asked for a child by name, or for every child of a name.

use crate::error::InfraError;

/// One element: its name, its text and its children.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Node {
    name: String,
    text: String,
    children: Vec<Node>,
}

impl Node {
    /// The element's text, without the blanks around it.
    #[must_use]
    pub fn text(&self) -> &str {
        self.text.trim()
    }

    /// The first child of that name.
    #[must_use]
    pub fn child(&self, name: &str) -> Option<&Self> {
        self.children.iter().find(|child| child.name == name)
    }

    /// The text of the first child of that name that has one.
    #[must_use]
    pub fn child_text(&self, name: &str) -> Option<&str> {
        self.children
            .iter()
            .filter(|child| child.name == name)
            .map(Self::text)
            .find(|text| !text.is_empty())
    }

    /// Every child of that name.
    #[must_use]
    pub fn children_named(&self, name: &str) -> impl Iterator<Item = &Self> {
        self.children.iter().filter(move |child| child.name == name)
    }
}

fn malformed(what: &str) -> InfraError {
    InfraError::OperationFailed(format!("EC2 answered with XML that cannot be read: {what}"))
}

fn unescape(text: &str) -> String {
    if !text.contains('&') {
        return text.to_owned();
    }
    text.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

/// Read `input` into the tree of its elements. The root stands for the
/// document, and its children are the elements of it.
///
/// # Errors
///
/// [`InfraError::OperationFailed`] when a tag is not closed, when one closes
/// what was not opened, or when a CDATA section or a comment has no end.
pub fn parse(input: &str) -> Result<Node, InfraError> {
    let mut stack = vec![Node { name: String::new(), text: String::new(), children: Vec::new() }];
    let mut rest = input;
    while let Some(open) = rest.find('<') {
        let before = &rest[..open];
        if !before.trim().is_empty() {
            stack
                .last_mut()
                .ok_or_else(|| malformed("no element is open"))?
                .text
                .push_str(&unescape(before));
        }
        let after = &rest[open + 1..];
        if let Some(inner) = after.strip_prefix("![CDATA[") {
            let end = inner.find("]]>").ok_or_else(|| malformed("a CDATA section has no end"))?;
            stack
                .last_mut()
                .ok_or_else(|| malformed("no element is open"))?
                .text
                .push_str(&inner[..end]);
            rest = &inner[end + 3..];
            continue;
        }
        let close = after.find('>').ok_or_else(|| malformed("a tag has no end"))?;
        let tag = &after[..close];
        rest = &after[close + 1..];
        if tag.starts_with('?') {
            continue;
        }
        if let Some(comment) = tag.strip_prefix("!--") {
            if !comment.ends_with("--") {
                let end = rest.find("-->").ok_or_else(|| malformed("a comment has no end"))?;
                rest = &rest[end + 3..];
            }
            continue;
        }
        if let Some(name) = tag.strip_prefix('/') {
            let node = stack.pop().ok_or_else(|| malformed("a tag is closed that is not open"))?;
            if stack.is_empty() || node.name != name.trim() {
                return Err(malformed("a tag is closed that is not open"));
            }
            stack.last_mut().ok_or_else(|| malformed("no element is open"))?.children.push(node);
            continue;
        }
        let empty = tag.ends_with('/');
        let name = tag.trim_end_matches('/').split_whitespace().next().unwrap_or_default();
        if name.is_empty() {
            return Err(malformed("an element has no name"));
        }
        let node = Node { name: name.to_owned(), text: String::new(), children: Vec::new() };
        let parent = stack.last_mut().ok_or_else(|| malformed("no element is open"))?;
        if empty {
            parent.children.push(node);
        } else {
            stack.push(node);
        }
    }
    if stack.len() != 1 {
        return Err(malformed("an element is not closed"));
    }
    stack.pop().ok_or_else(|| malformed("no element is open"))
}
