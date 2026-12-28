// SPDX-License-Identifier: AGPL-3.0-or-later

//! The few things asked of XML files.

use roxmltree::{Document, Node, ParsingOptions};

/// Elements in each other, more than any export has. A file made to be
/// deeper would run the stack out.
const DEPTH: usize = 500;

/// Reads a file, `None` when it is damaged.
pub(crate) fn parse(text: &str) -> Option<Document<'_>> {
    let options = ParsingOptions {
        allow_dtd: true,
        ..ParsingOptions::default()
    };
    let document = Document::parse_with_options(text, options).ok()?;
    let mut depth = 0;
    let mut node = document.root();
    loop {
        if let Some(child) = node.first_child() {
            depth += 1;
            node = child;
        } else {
            while node.next_sibling().is_none() {
                match node.parent() {
                    Some(parent) => node = parent,
                    None => return Some(document),
                }
                depth -= 1;
            }
            node = node.next_sibling()?;
        }
        if depth > DEPTH {
            return None;
        }
    }
}

/// The elements of a name anywhere in another.
pub(crate) fn named<'a, 'i>(node: Node<'a, 'i>, name: &str) -> impl Iterator<Item = Node<'a, 'i>> {
    let all = node.descendants().skip(1);
    all.filter(move |node| node.tag_name().name() == name && node.is_element())
}

/// The first element of a name right in another.
pub(crate) fn child<'a, 'i>(node: Node<'a, 'i>, name: &str) -> Option<Node<'a, 'i>> {
    let mut children = node.children();
    children.find(|node| node.is_element() && node.tag_name().name() == name)
}

/// All the text in a node.
pub(crate) fn text(node: Node) -> String {
    let texts = node.descendants().filter(Node::is_text);
    texts.filter_map(|node| node.text()).collect()
}

/// The text of the first element of a name right in another, without the
/// spaces around it.
pub(crate) fn child_text(node: Node, name: &str) -> String {
    child(node, name).map_or_else(String::new, |child| {
        crate::text::trim(&text(child)).to_owned()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_damaged_file_and_one_too_deep_are_refused() {
        assert!(parse("<!DOCTYPE a SYSTEM \"a.dtd\"><a><b>x</b></a>").is_some());
        assert!(parse("<a><b></a>").is_none());
        let nested = |depth: usize| "<a>".repeat(depth) + &"</a>".repeat(depth);
        assert!(parse(&nested(400)).is_some());
        assert!(parse(&nested(600)).is_none());
    }
}
