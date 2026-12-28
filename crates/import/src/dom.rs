// SPDX-License-Identifier: AGPL-3.0-or-later

//! A page as a tree that an importer can change before it becomes Markdown:
//! links lead to notes and files of the export, and what an app draws its
//! own way is made plain HTML.

use app_editor::from_html;
use base64::Engine as _;
use base64::alphabet;
use base64::engine::{DecodePaddingMode, GeneralPurpose, GeneralPurposeConfig};
use html5ever::tendril::TendrilSink;
use html5ever::tree_builder::TreeBuilderOpts;
use html5ever::{ParseOpts, parse_document};
use markup5ever_rcdom::{Handle, NodeData, RcDom};
use regex::Captures;

use crate::model::{Report, WarningKind, is_mark};
use crate::text::{is_space, re, trim};

/// Elements deeper than this are left out, their words kept.
const DEPTH: usize = 256;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Node {
    Text(String),
    Element(Element),
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Element {
    /// In small letters.
    pub name: String,
    pub attributes: Vec<(String, String)>,
    pub children: Vec<Node>,
}

/// A page read as a browser reads it.
pub(crate) struct Page {
    pub title: String,
    pub body: Element,
}

pub(crate) fn page(html: &str) -> Page {
    let options = ParseOpts {
        tree_builder: TreeBuilderOpts {
            scripting_enabled: false,
            ..TreeBuilderOpts::default()
        },
        ..ParseOpts::default()
    };
    let dom = parse_document(RcDom::default(), options).one(html);
    let mut document = Element::default();
    document.children = children(&dom.document, 0);
    let title = document.find(|e| e.name == "title").map(Element::text);
    Page {
        title: title.map_or_else(String::new, |title| crate::text::one_line(&title)),
        body: document.take(|e| e.name == "body").unwrap_or_default(),
    }
}

/// What a page shows.
pub(crate) fn body(html: &str) -> Element {
    page(html).body
}

fn children(node: &Handle, depth: usize) -> Vec<Node> {
    let mut out = Vec::new();
    for child in node.children.borrow().iter() {
        match &child.data {
            NodeData::Text { contents } => {
                // letters the marks are made of would be read as some
                out.push(Node::Text(contents.borrow().replace(is_mark, "")));
            }
            NodeData::Element { .. } if depth >= DEPTH => out.push(Node::Text(words(child))),
            NodeData::Element { name, attrs, .. } => {
                let attributes = attrs.borrow();
                let attributes = attributes.iter().map(|attribute| {
                    let value = attribute.value.replace(is_mark, "");
                    (attribute.name.local.to_string(), value)
                });
                let mut children = children(child, depth + 1);
                if &*name.local == "svg" {
                    // the name of a drawing is not one of the page
                    children.retain(|c| !matches!(c, Node::Element(e) if e.name == "title"));
                }
                out.push(Node::Element(Element {
                    name: name.local.to_string(),
                    attributes: attributes.collect(),
                    children,
                }));
            }
            _ => {}
        }
    }
    out
}

/// The words in a node however deep they are.
fn words(node: &Handle) -> String {
    let mut out = String::new();
    let mut left = vec![node.clone()];
    while let Some(node) = left.pop() {
        if let NodeData::Text { contents } = &node.data {
            out.push_str(&contents.borrow());
        }
        left.extend(node.children.borrow().iter().rev().cloned());
    }
    out.replace(is_mark, "")
}

impl From<Element> for Node {
    fn from(element: Element) -> Self {
        Self::Element(element)
    }
}

impl Node {
    fn element(&self) -> Option<&Element> {
        match self {
            Self::Element(element) => Some(element),
            Self::Text(_) => None,
        }
    }

    fn text(&self) -> String {
        match self {
            Self::Element(element) => element.text(),
            Self::Text(text) => text.clone(),
        }
    }
}

impl Element {
    pub fn new(name: &str, children: Vec<Node>) -> Self {
        Self {
            name: name.to_owned(),
            attributes: Vec::new(),
            children,
        }
    }

    /// An element with a text in it.
    pub fn saying(name: &str, text: &str) -> Self {
        Self::new(name, vec![Node::Text(text.to_owned())])
    }

    #[must_use]
    pub fn with(mut self, attribute: &str, value: &str) -> Self {
        self.set(attribute, value);
        self
    }

    pub fn get(&self, attribute: &str) -> Option<&str> {
        let mut own = self.attributes.iter();
        let found = own.find(|(name, _)| name == attribute)?;
        Some(&found.1)
    }

    pub fn set(&mut self, attribute: &str, value: &str) {
        self.attributes.retain(|(name, _)| name != attribute);
        self.attributes
            .push((attribute.to_owned(), value.to_owned()));
    }

    pub fn is(&self, names: &[&str]) -> bool {
        names.contains(&self.name.as_str())
    }

    pub fn has_class(&self, class: &str) -> bool {
        let own = self.get("class").unwrap_or_default();
        own.split_ascii_whitespace().any(|own| own == class)
    }

    /// The elements right in it.
    pub fn elements(&self) -> impl Iterator<Item = &Self> {
        self.children.iter().filter_map(Node::element)
    }

    /// All the text in it.
    pub fn text(&self) -> String {
        self.children.iter().map(Node::text).collect()
    }

    /// The first element in it, however deep, that `wanted` takes.
    pub fn find(&self, wanted: impl Fn(&Self) -> bool) -> Option<&Self> {
        self.find_in(&wanted)
    }

    fn find_in(&self, wanted: &dyn Fn(&Self) -> bool) -> Option<&Self> {
        self.elements().find_map(|element| {
            if wanted(element) {
                Some(element)
            } else {
                element.find_in(wanted)
            }
        })
    }

    /// Every element in it that `wanted` takes, in their order.
    pub fn all<'a>(&'a self, wanted: &dyn Fn(&Self) -> bool) -> Vec<&'a Self> {
        let mut found = Vec::new();
        for element in self.elements() {
            if wanted(element) {
                found.push(element);
            }
            found.append(&mut element.all(wanted));
        }
        found
    }

    /// Where the first element that `wanted` takes is: its place in this
    /// one, then in that, and so on.
    pub fn path_to(&self, wanted: &dyn Fn(&Self) -> bool) -> Option<Vec<usize>> {
        self.children.iter().enumerate().find_map(|(at, child)| {
            let child = child.element()?;
            if wanted(child) {
                return Some(vec![at]);
            }
            let mut path = child.path_to(wanted)?;
            path.insert(0, at);
            Some(path)
        })
    }

    /// The element at a path of [`Element::path_to`].
    pub fn at(&mut self, path: &[usize]) -> Option<&mut Self> {
        let Some((first, rest)) = path.split_first() else {
            return Some(self);
        };
        match self.children.get_mut(*first)? {
            Node::Element(element) => element.at(rest),
            Node::Text(_) => None,
        }
    }

    /// Takes the first element that `wanted` takes out of it.
    pub fn take(&mut self, wanted: impl Fn(&Self) -> bool) -> Option<Self> {
        let path = self.path_to(&wanted)?;
        let (last, above) = path.split_last()?;
        match self.at(above)?.children.remove(*last) {
            Node::Element(element) => Some(element),
            Node::Text(_) => None,
        }
    }

    /// Goes through all elements in it, those around others first. What
    /// `change` gives takes the place of an element, and is gone through too.
    pub fn replace(&mut self, change: &mut dyn FnMut(&mut Self) -> Option<Vec<Node>>) {
        let mut left = std::mem::take(&mut self.children);
        left.reverse();
        while let Some(node) = left.pop() {
            let mut element = match node {
                Node::Element(element) => element,
                Node::Text(_) => {
                    self.children.push(node);
                    continue;
                }
            };
            if let Some(new) = change(&mut element) {
                left.extend(new.into_iter().rev());
            } else {
                element.replace(change);
                self.children.push(Node::Element(element));
            }
        }
    }

    /// What is in it as HTML.
    fn html(&self, out: &mut String) {
        for child in &self.children {
            match child {
                Node::Text(text) => escape(text, out),
                Node::Element(element) => {
                    out.push('<');
                    out.push_str(&element.name);
                    for (name, value) in &element.attributes {
                        out.push(' ');
                        out.push_str(name);
                        out.push_str("=\"");
                        escape(value, out);
                        out.push('"');
                    }
                    out.push('>');
                    if element.is(&VOID) {
                        continue;
                    }
                    // a line break right after the tag would not be read
                    if element.name == "pre" {
                        out.push('\n');
                    }
                    element.html(out);
                    out.push_str("</");
                    out.push_str(&element.name);
                    out.push('>');
                }
            }
        }
    }
}

const VOID: [&str; 14] = [
    "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "param", "source",
    "track", "wbr",
];

fn escape(text: &str, out: &mut String) {
    for letter in text.chars() {
        match letter {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            letter => out.push(letter),
        }
    }
}

/// A link to a note, `target` standing for its title. An empty `label` says
/// nothing more than the title.
pub(crate) fn note_link(target: &str, label: &str) -> Element {
    let link = Element::new("a", Vec::new()).with("data-wiki", "");
    let link = link.with("data-target", target);
    // what would end the link
    let label = label.replace(['[', ']', '|'], "");
    let label = crate::text::one_line(&label);
    if label.is_empty() {
        link
    } else {
        link.with("data-alias", &label)
    }
}

/// An item of a task list: whether it is done, and what is in it.
pub(crate) struct Task {
    pub done: bool,
    pub content: Vec<Node>,
}

const BLOCKS: [&str; 13] = [
    "div",
    "p",
    "ul",
    "ol",
    "table",
    "blockquote",
    "pre",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
];

fn is_block(element: &Element) -> bool {
    element.is(&BLOCKS) || element.name == "hr"
}

fn is_tasks(element: &Element) -> bool {
    element.name == "ul" && element.get("data-type") == Some("taskList")
}

/// A task list. The text of an item is in its paragraph and what is nested
/// under it comes after: a block inside of a paragraph would split it, and
/// leave its text out of the task.
pub(crate) fn task_list(tasks: impl IntoIterator<Item = Task>) -> Element {
    let items = tasks.into_iter().map(|task| {
        let mut words = Vec::new();
        let mut nested = Vec::new();
        for node in task.content {
            match node {
                Node::Element(element) if is_block(&element) => {
                    if element.is(&["div", "p"]) && element.find(is_block).is_none() {
                        words.extend(element.children);
                    } else if element.text().contains(|c| !is_space(c)) {
                        nested.push(Node::Element(element));
                    }
                }
                node => words.push(node),
            }
        }
        nested.insert(0, Element::new("p", words).into());
        let done = if task.done { "true" } else { "false" };
        let item = Element::new("li", nested).with("data-type", "taskItem");
        item.with("data-checked", done).into()
    });
    Element::new("ul", items.collect()).with("data-type", "taskList")
}

/// Makes task lists that follow each other one, as they read.
pub(crate) fn join_task_lists(root: &mut Element) {
    let mut joined: Vec<Node> = Vec::with_capacity(root.children.len());
    for mut node in std::mem::take(&mut root.children) {
        if let Node::Element(element) = &mut node {
            join_task_lists(element);
            let before = joined.iter_mut().rev().find_map(|node| match node {
                Node::Element(element) => Some(element),
                Node::Text(_) => None,
            });
            if is_tasks(element)
                && let Some(before) = before.filter(|before| is_tasks(before))
            {
                before.children.append(&mut element.children);
                continue;
            }
        }
        joined.push(node);
    }
    root.children = joined;
}

/// The box to tick at the start of an item, right in it or in its paragraph.
fn tick_box(item: &Element) -> Option<Vec<usize>> {
    let is_box = |element: &Element| {
        let kind = element.get("type").unwrap_or_default();
        element.name == "input" && kind.eq_ignore_ascii_case("checkbox")
    };
    let right_in = |element: &Element| {
        let mut children = element.children.iter();
        children.position(|child| child.element().is_some_and(is_box))
    };
    let in_paragraph = || {
        let mut children = item.children.iter().enumerate();
        children.find_map(|(at, child)| {
            let paragraph = child.element().filter(|child| child.name == "p")?;
            Some(vec![at, right_in(paragraph)?])
        })
    };
    right_in(item).map(|at| vec![at]).or_else(in_paragraph)
}

/// Lists whose items all have a box to tick, as task lists.
fn boxes_to_tasks(root: &mut Element) {
    root.replace(&mut |list| {
        let boxed = |item: &Element| item.name == "li" && tick_box(item).is_some();
        let some = list.elements().next().is_some();
        if list.name != "ul" || !some || !list.elements().all(boxed) {
            return None;
        }
        let tasks = std::mem::take(&mut list.children).into_iter();
        let tasks = tasks.filter_map(|node| match node {
            Node::Element(item) => Some(item),
            Node::Text(_) => None,
        });
        let tasks = tasks.map(|mut item| {
            let path = tick_box(&item).unwrap_or_default();
            let ticked = item
                .at(&path)
                .is_some_and(|own| own.get("checked").is_some());
            if let Some((at, above)) = path.split_last()
                && let Some(holder) = item.at(above)
            {
                holder.children.remove(*at);
            }
            Task {
                done: ticked,
                content: item.children,
            }
        });
        Some(vec![task_list(tasks).into()])
    });
    join_task_lists(root);
}

/// Makes the first row of a table without a header its header, where it
/// would have an empty one.
fn head_tables(root: &mut Element) {
    root.replace(&mut |table| {
        if table.name == "table" && table.find(|e| e.name == "th").is_none() {
            let row = table.path_to(&|e| e.name == "tr");
            if let Some(row) = row.and_then(|path| table.at(&path)) {
                for cell in &mut row.children {
                    if let Node::Element(cell) = cell
                        && cell.name == "td"
                    {
                        "th".clone_into(&mut cell.name);
                    }
                }
            }
        }
        None
    });
}

/// Elements with no place in a note. What is in them goes too.
const DROPPED: [&str; 12] = [
    "script", "style", "noscript", "iframe", "object", "embed", "form", "textarea", "canvas",
    "video", "audio", "template",
];

/// Takes out what has no place in a note, and says the names of it.
fn drop_foreign(root: &mut Element) -> Vec<String> {
    let mut dropped: Vec<String> = Vec::new();
    root.replace(&mut |element| {
        let mut seen = |element: &Element| {
            if (element.is(&DROPPED) || element.name == "svg") && !dropped.contains(&element.name) {
                dropped.push(element.name.clone());
            }
        };
        // a stray field of a form is noise, no lost content
        let gone = element.is(&DROPPED) || element.is(&["svg", "button", "input", "select"]);
        gone.then(|| {
            seen(element);
            element.all(&|_| true).into_iter().for_each(seen);
            Vec::new()
        })
    });
    dropped
}

/// Base64 as its bytes, spaces and line breaks passed over.
pub(crate) fn base64(text: &str) -> Option<Vec<u8>> {
    const LENIENT: GeneralPurpose = GeneralPurpose::new(
        &alphabet::STANDARD,
        GeneralPurposeConfig::new()
            .with_decode_allow_trailing_bits(true)
            .with_decode_padding_mode(DecodePaddingMode::Indifferent),
    );
    let text: String = text.chars().filter(|c| !c.is_ascii_whitespace()).collect();
    LENIENT.decode(text).ok()
}

/// The bytes and the media type of a `data:` address, `None` when it is
/// another, and its bytes `None` when they are damaged.
pub(crate) fn data_url(url: &str) -> Option<(String, Option<Vec<u8>>)> {
    let (head, data) = url.strip_prefix("data:")?.split_once(',')?;
    let mut parts = head.split(';');
    let mime = match parts.next().map(trim) {
        None | Some("") => "application/octet-stream",
        Some(mime) => mime,
    };
    let bytes = if parts.any(|part| trim(part).eq_ignore_ascii_case("base64")) {
        base64(data)
    } else {
        Some(crate::text::decoded(data).into_bytes())
    };
    Some((mime.to_owned(), bytes))
}

/// Shows what a page hides, as a menu would when it is opened: its words
/// are not left out without a word.
fn unhide(root: &mut Element) {
    root.replace(&mut |element| {
        element.attributes.retain(|(name, _)| name != "hidden");
        if let Some(style) = element.get("style") {
            let hides = re!(r"(?i)(^|;)\s*(display|visibility|mso-hide)\s*:[^;]*");
            let shown = hides.replace_all(style, "$1").into_owned();
            element.set("style", &shown);
        }
        None
    });
}

/// Takes pictures out of the links they are in: a picture of a note leads
/// nowhere.
fn unlink_pictures(root: &mut Element) {
    root.replace(&mut |link| {
        let is_picture = |element: &Element| element.name == "img";
        if link.name != "a" || link.find(is_picture).is_none() {
            return None;
        }
        let children = std::mem::take(&mut link.children).into_iter();
        let parts = children.map(|node| match node {
            Node::Element(own) if is_picture(&own) || own.find(is_picture).is_some() => own.into(),
            words => Node::Element(Element {
                children: vec![words],
                ..link.clone()
            }),
        });
        Some(parts.collect())
    });
}

/// The title and the size of a picture as Markdown says them, after its
/// address.
fn layout(picture: &Element) -> String {
    let title = picture.get("title").unwrap_or_default().replace('"', "'");
    let title = crate::text::one_line(&title);
    let title = if title.is_empty() {
        title
    } else {
        format!(" \"{title}\"")
    };
    let size = |name| {
        let size = picture.get(name)?.trim().parse::<f64>().ok()?;
        (size >= 1.0).then(|| format!("{name}={}", size.round()))
    };
    let sizes: Vec<String> = ["width", "height"].into_iter().filter_map(size).collect();
    if sizes.is_empty() {
        format!("{title})")
    } else {
        format!("{title}){{{}}}", sizes.join(" "))
    }
}

/// The words of an element as Markdown. `title` is that of the note they are
/// of, for what had to be left out.
pub(crate) fn markdown(mut root: Element, title: &str, report: &mut Report) -> String {
    boxes_to_tasks(&mut root);
    unhide(&mut root);
    unlink_pictures(&mut root);
    head_tables(&mut root);
    for name in drop_foreign(&mut root) {
        report.of(title, WarningKind::Dropped, name);
    }
    // the marks for notes and files hold any text, which an address or a
    // link could not: numbers stand for them meanwhile. So they do for
    // pictures of the web, which have a size to keep as well
    let mut marks: Vec<(String, String)> = Vec::new();
    root.replace(&mut |element| {
        let picture = element.name == "img";
        let layout = if picture {
            layout(element)
        } else {
            ")".to_owned()
        };
        for (name, value) in &mut element.attributes {
            let address = picture && name == "src" && layout.len() > 1;
            if value.contains(is_mark) || address && value.starts_with("http") {
                let number = format!("\u{e000}{}\u{e004}", marks.len());
                marks.push((std::mem::replace(value, number), layout.clone()));
            }
        }
        None
    });
    // said to be of this app, its pictures can be files of the note
    let mut html = String::from("<div data-pm-slice=\"\">");
    root.html(&mut html);
    html.push_str("</div>");
    let text = from_html(&html, None).replace('\u{a0}', " ");
    let number = re!("\u{e000}(\\d+)\u{e004}(\\)?)");
    let text = number.replace_all(&text, |found: &Captures| {
        let mark = found[1].parse().ok().and_then(|at: usize| marks.get(at));
        let Some((mark, layout)) = mark else {
            return String::new();
        };
        let end = if found[2].is_empty() { "" } else { layout };
        format!("{mark}{end}")
    });
    trim(&re!(r"\n{3,}").replace_all(&text, "\n\n")).to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{file_ref, note_ref};

    fn read(html: &str) -> (String, Vec<String>) {
        let mut progress = |_, _| {};
        let mut report = Report::new(&mut progress);
        let text = markdown(body(html), "Note", &mut report);
        let dropped = report.warnings.into_iter().map(|warning| warning.detail);
        (text, dropped.collect())
    }

    #[test]
    fn a_page_becomes_markdown_with_its_links_to_notes() {
        let link = note_ref("a\nkey]", "K");
        let picture = file_ref("Beach: day (1).png");
        let html = "<html><head><title>x</title><style>p{}</style></head><body>
             <h2>Title</h2><p>Some <b>bold</b>&nbsp;and <i>italic</i> <a href=\"https://e.org\">link</a></p>
             <ul><li>one</li><li>two</li></ul>
             <pre>let a = 1\nlet b = 2</pre>
             <script>alert(1)</script>
             <p><a data-wiki data-target=\"x\" data-alias=\"other\">other</a></p>
             <p><img src=\"pic.png\" alt=\"pic\"></p>
             <table><tr><th>A</th><th>B</th></tr><tr><td>1</td><td>2</td></tr></table>
             </body></html>";
        let mut page = body(html);
        page.replace(&mut |element| {
            match element.name.as_str() {
                "a" if element.get("data-wiki").is_some() => element.set("data-target", &link),
                "img" => element.set("src", &picture),
                _ => {}
            }
            None
        });
        let mut progress = |_, _| {};
        let mut report = Report::new(&mut progress);
        let text = markdown(page, "Note", &mut report);
        let parts = [
            "## Title\n\nSome **bold** and *italic* [link](https://e.org)\n\n- one\n- two",
            "```\nlet a = 1\nlet b = 2\n```",
            &format!("[[{link}|other]]\n\n![pic]({picture})"),
            "| A | B |\n| --- | --- |\n| 1 | 2 |",
        ];
        assert_eq!(text, parts.join("\n\n"));
        assert_eq!(report.warnings.len(), 1);
        assert_eq!(report.warnings[0].detail, "script");
    }

    #[test]
    fn lists_of_boxes_are_one_task_list() {
        let item = |ticked: &str, text: &str| {
            format!("<ul><li><p><input type=checkbox {ticked}> {text}</p></li></ul>")
        };
        let html = item("checked", "dig") + " " + &item("", "plant");
        assert_eq!(read(&html).0, "- [x] dig\n- [ ] plant");
    }

    #[test]
    fn what_has_no_place_in_a_note_is_named_once() {
        let html = "<svg><style>a{}</style><title>Logo</title></svg><p>text<button>Go</button></p>\
            <video><source src=a></video><video></video>";
        let (text, dropped) = read(html);
        assert_eq!(text, "text");
        assert_eq!(dropped, ["svg", "style", "video"]);
    }

    #[test]
    fn pictures_keep_their_size_and_leave_their_links() {
        let html = "<a href=\"https://e.org\">see <img src=\"https://e.org/a.png\" width=\"200\" \
            height=\"80.4\" title='A \"vine\"'></a><img src=\"https://e.org/b.png\" width=\"50%\">";
        assert_eq!(
            read(html).0,
            "[see](https://e.org) ![](https://e.org/a.png \"A 'vine'\"){width=200 height=80}\
             ![](https://e.org/b.png)"
        );
    }

    #[test]
    fn what_a_page_hides_is_no_less_of_the_note() {
        let html = "<p hidden>one</p><p style=\"display: none; font-weight: bold\">two</p>";
        assert_eq!(read(html).0, "one\n\n**two**");
    }

    #[test]
    fn a_page_nested_without_end_keeps_its_words() {
        let html = "<div>".repeat(3000) + "deep";
        assert_eq!(read(&html).0, "deep");
    }
}
