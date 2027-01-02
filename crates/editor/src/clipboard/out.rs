// SPDX-License-Identifier: AGPL-3.0-or-later

//! What is copied from a note as HTML, for mail and word processors. What
//! only this app knows is said in a way any of them shows: a link to a note
//! by its title, a callout as a quote with its title in bold.

use pulldown_cmark::{Alignment, CodeBlockKind, Event, HeadingLevel, LinkType, Tag, TagEnd, html};

use crate::document::Document;
use crate::rich::{Object, Rich, Style};
use crate::row::{Align, Item, Kind, Level, Marker, Row};

/// `markdown` as HTML. With `even`, paragraphs say that there is no room
/// between them: other apps draw some around each that says nothing.
#[must_use]
pub fn to_html(markdown: &str, even: bool) -> String {
    let document = Document::new(markdown.trim_end_matches(['\r', '\n']));
    let mut page = Page {
        even,
        ..Page::default()
    };
    let first = document.row(0);
    if document.len() == 1 && first.kind == Kind::Paragraph && first.levels.is_empty() {
        // a few words go in a line, not on one of their own
        page.words(&first.rich);
    } else {
        let empty = |row: usize| {
            let row = document.row(row);
            row.kind == Kind::Paragraph && row.levels.is_empty() && row.rich.is_empty()
        };
        for index in 0..document.len() {
            // the room other apps leave is this line
            let between = index > 0 && index + 1 < document.len();
            if !even && between && empty(index) && !empty(index - 1) && !empty(index + 1) {
                continue;
            }
            let shared = index
                .checked_sub(1)
                .map_or(0, |above| document.shared(above, index));
            page.enter(&document.row(index).levels, shared);
            page.row(document.row(index));
        }
        page.leave(0, None);
    }
    let mut out = String::new();
    html::push_html(&mut out, page.events.into_iter());
    out
}

/// Whether an address leads somewhere outside of the notes too.
fn outside(url: &str) -> bool {
    let scheme = url.split_once(':').map_or("", |(scheme, _)| scheme);
    [
        "http", "https", "mailto", "tel", "ftp", "ftps", "sms", "xmpp",
    ]
    .iter()
    .any(|known| scheme.eq_ignore_ascii_case(known))
}

/// The marks around words and their tags.
fn marks(style: &Style) -> Vec<(Tag<'static>, TagEnd)> {
    [
        (style.bold, Tag::Strong, TagEnd::Strong),
        (style.italic, Tag::Emphasis, TagEnd::Emphasis),
        (style.strike, Tag::Strikethrough, TagEnd::Strikethrough),
    ]
    .into_iter()
    .filter_map(|(on, start, end)| on.then_some((start, end)))
    .collect()
}

#[derive(Default)]
struct Page {
    events: Vec<Event<'static>>,
    /// The quotes and the items open, the outermost first.
    open: Vec<Level>,
    /// No room around paragraphs.
    even: bool,
}

impl Page {
    fn push(&mut self, event: Event<'static>) {
        self.events.push(event);
    }

    fn text(&mut self, text: &str) {
        self.push(Event::Text(text.to_owned().into()));
    }

    /// Closes what is open and is not around the next row, and opens what is.
    fn enter(&mut self, levels: &[Level], shared: usize) {
        self.leave(shared, levels.get(shared));
        for level in &levels[self.open.len()..] {
            match level {
                Level::Quote | Level::Callout(_) => {
                    self.push(Event::Start(Tag::BlockQuote(None)));
                }
                Level::Item(item) if item.marker != Marker::Note => self.item(item),
                Level::Item(_) | Level::Fold(_) => {}
            }
            self.open.push(level.clone());
        }
    }

    fn item(&mut self, item: &Item) {
        // the list stays open from one item to the next
        if !matches!(self.events.last(), Some(Event::End(TagEnd::Item))) {
            let start = match item.marker {
                Marker::Number(number, _) => Some(number.into()),
                _ => None,
            };
            self.push(Event::Start(Tag::List(start)));
        }
        self.push(Event::Start(Tag::Item));
        if let Some(ticked) = item.task {
            self.push(Event::TaskListMarker(ticked));
        }
    }

    /// Closes what is open past `depth`. The list of the last item stays open
    /// when `next` is another one of it.
    fn leave(&mut self, depth: usize, next: Option<&Level>) {
        while self.open.len() > depth {
            let Some(level) = self.open.pop() else {
                return;
            };
            match level {
                Level::Quote | Level::Callout(_) => {
                    self.push(Event::End(TagEnd::BlockQuote(None)));
                }
                Level::Item(item) if item.marker != Marker::Note => {
                    self.push(Event::End(TagEnd::Item));
                    let goes_on = self.open.len() == depth
                        && matches!(next, Some(Level::Item(next)) if next.marker.same_list(item.marker));
                    if !goes_on {
                        let numbers = matches!(item.marker, Marker::Number(..));
                        self.push(Event::End(TagEnd::List(numbers)));
                    }
                }
                Level::Item(_) | Level::Fold(_) => {}
            }
        }
    }

    fn row(&mut self, row: &Row) {
        match row.kind {
            Kind::Paragraph => self.paragraph(row),
            Kind::Heading(depth) => {
                let level = HeadingLevel::try_from(usize::from(depth)).unwrap_or(HeadingLevel::H6);
                self.push(Event::Start(Tag::Heading {
                    level,
                    id: None,
                    classes: Vec::new(),
                    attrs: Vec::new(),
                }));
                self.words(&row.rich);
                self.push(Event::End(TagEnd::Heading(level)));
            }
            Kind::Divider => self.push(Event::Rule),
            Kind::Code => {
                let language = (*row.language).to_owned();
                self.code(CodeBlockKind::Fenced(language.into()), row);
            }
            Kind::Math | Kind::Block | Kind::Source => self.code(CodeBlockKind::Indented, row),
            Kind::Cell { line, column } => self.cell(row, line, column),
            Kind::Title | Kind::Summary => self.title(row),
        }
    }

    fn paragraph(&mut self, row: &Row) {
        let tight = matches!(row.levels.last(), Some(Level::Item(item))
            if item.first && !item.loose && item.marker != Marker::Note);
        if tight {
            return self.words(&row.rich);
        }
        if self.even {
            self.push(Event::Html("<p style=\"margin:0\">".into()));
        } else {
            self.push(Event::Start(Tag::Paragraph));
        }
        if let Some(Level::Item(Item {
            label: Some(label),
            first: true,
            ..
        })) = row.levels.last()
        {
            self.raised(label);
            self.text(" ");
        }
        if row.rich.is_empty() {
            // an empty paragraph has no height
            self.push(Event::HardBreak);
        }
        self.words(&row.rich);
        self.push(if self.even {
            Event::Html("</p>\n".into())
        } else {
            Event::End(TagEnd::Paragraph)
        });
    }

    fn code(&mut self, kind: CodeBlockKind<'static>, row: &Row) {
        self.push(Event::Start(Tag::CodeBlock(kind)));
        self.text(row.rich.text());
        self.push(Event::End(TagEnd::CodeBlock));
    }

    /// The first line of a callout or a section. A callout with no title is
    /// called by what it is.
    fn title(&mut self, row: &Row) {
        self.push(Event::Start(Tag::Paragraph));
        self.push(Event::Start(Tag::Strong));
        match row.levels.last() {
            Some(Level::Callout(callout)) if row.rich.is_empty() => {
                let mut letters = callout.kind.chars();
                let first = letters.next().map(|sign| sign.to_uppercase().to_string());
                self.text(&(first.unwrap_or_default() + letters.as_str()));
            }
            _ => {
                // all of it is bold already
                let plain = |style: &mut Style| style.bold = false;
                self.words(&row.rich.restyled(0..row.rich.len(), plain));
            }
        }
        self.push(Event::End(TagEnd::Strong));
        self.push(Event::End(TagEnd::Paragraph));
    }

    fn cell(&mut self, row: &Row, line: usize, column: usize) {
        let Some(grid) = &row.grid else {
            return;
        };
        if (line, column) == (0, 0) {
            let columns = grid.columns.iter().map(|align| match align {
                Align::None => Alignment::None,
                Align::Left => Alignment::Left,
                Align::Center => Alignment::Center,
                Align::Right => Alignment::Right,
            });
            self.push(Event::Start(Tag::Table(columns.collect())));
        }
        let (start, end) = if line == 0 {
            (Tag::TableHead, TagEnd::TableHead)
        } else {
            (Tag::TableRow, TagEnd::TableRow)
        };
        if column == 0 {
            self.push(Event::Start(start));
        }
        self.push(Event::Start(Tag::TableCell));
        self.words(&row.rich);
        self.push(Event::End(TagEnd::TableCell));
        if column + 1 == grid.columns.len() {
            self.push(Event::End(end));
            if line + 1 == grid.lines {
                self.push(Event::End(TagEnd::Table));
            }
        }
    }

    fn words(&mut self, rich: &Rich) {
        let mut open = None;
        for (range, style) in rich.stretches() {
            let link = style.link.as_ref().filter(|link| outside(&link.url));
            if open != link {
                if open.is_some() {
                    self.push(Event::End(TagEnd::Link));
                }
                if let Some(link) = link {
                    self.push(Event::Start(Tag::Link {
                        link_type: LinkType::Inline,
                        dest_url: link.url.clone().into(),
                        title: link.title.clone().into(),
                        id: "".into(),
                    }));
                }
                open = link;
            }
            self.stretch(&rich.text()[range], style);
        }
        if open.is_some() {
            self.push(Event::End(TagEnd::Link));
        }
    }

    fn stretch(&mut self, words: &str, style: &Style) {
        let marks = marks(style);
        if style.underline {
            self.push(Event::InlineHtml("<u>".into()));
        }
        for (start, _) in &marks {
            self.push(Event::Start(start.clone()));
        }
        if let Some(atom) = &style.atom {
            for _ in words.chars() {
                self.object(&atom.object, &atom.said());
            }
        } else if style.code {
            self.push(Event::Code(words.to_owned().into()));
        } else {
            for (index, line) in words.split('\n').enumerate() {
                if index > 0 {
                    self.push(Event::HardBreak);
                }
                self.text(line);
            }
        }
        for (_, end) in marks.into_iter().rev() {
            self.push(Event::End(end));
        }
        if style.underline {
            self.push(Event::InlineHtml("</u>".into()));
        }
    }

    fn object(&mut self, object: &Object, said: &str) {
        match object {
            Object::Note { .. } => self.text(said),
            Object::Footnote(label) => self.raised(label),
            Object::Image(image) if outside(&image.url) => {
                self.push(Event::Start(Tag::Image {
                    link_type: LinkType::Inline,
                    dest_url: image.url.clone().into(),
                    title: image.title.clone().into(),
                    id: "".into(),
                }));
                self.text(&image.alt);
                self.push(Event::End(TagEnd::Image));
            }
            // a file of the notes is nowhere for another app
            Object::Image(image) => self.text(&image.alt),
        }
    }

    fn raised(&mut self, label: &str) {
        self.push(Event::Start(Tag::Superscript));
        self.text(label);
        self.push(Event::End(TagEnd::Superscript));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clipboard::from_html;

    fn html(markdown: &str) -> String {
        to_html(markdown, false).replace('\n', "")
    }

    #[test]
    fn a_few_words_are_in_no_paragraph() {
        assert_eq!(
            html("a **b *c*** ~~d~~ `e<` <u>f</u>"),
            "a <strong>b </strong><strong><em>c</em></strong> <del>d</del> \
             <code>e&lt;</code> <u>f</u>"
        );
        assert_eq!(html("a  \nb"), "<p>a  </p><p>b</p>");
    }

    #[test]
    fn signs_of_html_are_words() {
        assert_eq!(
            html("1 \\< 2 \\& <script>x</script>"),
            "1 &lt; 2 &amp; &lt;script&gt;x&lt;/script&gt;"
        );
        assert_eq!(
            html("[a](https://b.c/?d=\"e\"&f)"),
            "<a href=\"https://b.c/?d=%22e%22&amp;f\">a</a>"
        );
        assert_eq!(html("[a](javascript:b)"), "a");
    }

    #[test]
    fn lists_keep_their_shape() {
        assert_eq!(
            html("- a\n- b\n  1. c\n  2. d\n- e"),
            "<ul><li>a</li><li>b<ol><li>c</li><li>d</li></ol></li><li>e</li></ul>"
        );
        assert_eq!(
            html("3. a\n4. b\n\ntext"),
            "<ol start=\"3\"><li>a</li><li>b</li></ol><p>text</p>"
        );
        assert_eq!(
            html("- [x] a\n- [ ] b"),
            "<ul><li><input disabled=\"\" type=\"checkbox\" checked=\"\"/>a</li>\
             <li><input disabled=\"\" type=\"checkbox\"/>b</li></ul>"
        );
        assert_eq!(
            html("- a\n\n  b\n- c"),
            "<ul><li>a<p>b</p></li><li>c</li></ul>"
        );
    }

    #[test]
    fn a_table_has_its_header_and_its_columns() {
        assert_eq!(
            html("| a | b |\n| --- | --: |\n| c | **d** |"),
            "<table><thead><tr><th>a</th><th style=\"text-align: right\">b</th></tr></thead>\
             <tbody><tr><td>c</td><td style=\"text-align: right\"><strong>d</strong></td></tr>\
             </tbody></table>"
        );
    }

    #[test]
    fn what_only_this_app_knows_is_said() {
        assert_eq!(
            html("see [[Garden#Beds]] and [[A|b]]"),
            "see Garden \u{203a} Beds and b"
        );
        assert_eq!(html("![Tomatoes](attachments/t.png){width=60}"), "Tomatoes");
        assert_eq!(html("[a.pdf](attachments/a.pdf)"), "a.pdf");
        assert_eq!(
            html("> [!warning]\n> a\n\n> [!note] **b**\n> c"),
            "<blockquote><p><strong>Warning</strong></p><p>a</p></blockquote><blockquote><p><strong>b</strong></p><p>c</p></blockquote>"
        );
        assert_eq!(
            html("<details>\n<summary>a</summary>\n\nb\n\n</details>"),
            "<p><strong>a</strong></p><p>b</p>"
        );
        assert_eq!(
            html("a[^1]\n\n[^1]: b"),
            "<p>a<sup>1</sup></p><p><sup>1</sup> b</p>"
        );
    }

    #[test]
    fn code_is_as_it_was() {
        assert_eq!(
            to_html("```rust\nif a < b {\n    c\n}\n```", false),
            "<pre><code class=\"language-rust\">if a &lt; b {\n    c\n}</code></pre>\n"
        );
    }

    #[test]
    fn comes_back_as_it_went() {
        for note in [
            "# a\n\nb **c** *d* [e](https://f.g)\n\n---\n\nh",
            "- a\n- b\n  1. c\n  2. d\n- e",
            "> a\n>\n> - b\n\n```js\nc\n  d\n```",
            "| a | b |\n| --- | --- |\n| c | d |",
        ] {
            assert_eq!(from_html(&to_html(note, true), None).trim_end(), note);
        }
    }
}
