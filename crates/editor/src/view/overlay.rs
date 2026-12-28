// SPDX-License-Identifier: AGPL-3.0-or-later

//! What shows over the note while it is written: the buttons of a table, the
//! languages of a block of code, the notes a link can lead to.

use std::rc::Rc;

use gpui::prelude::*;
use gpui::{
    AnyElement, App, Context, CursorStyle, Div, Pixels, Role, ScrollHandle, SharedString, Stateful,
    Window, deferred, div, point, px, svg,
};

use super::Editor;
use crate::document::Place;
use crate::edit::{Editing, Side};
use crate::highlight;
use crate::rich::{ATOM, Atom, Object, Rich, Style};
use crate::row::Kind;

macro_rules! icon {
    ($name:literal) => {
        include_bytes!(concat!(
            "../../../../apps/client/src/lib/icons/lucide/",
            $name,
            ".svg"
        ))
    };
}

/// A note, or a heading in one, that a link can lead to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Suggestion {
    /// The title of the note, empty for the one being written.
    pub title: String,
    /// The heading, empty for the note itself.
    pub heading: String,
}

/// Where the editor finds the notes a link can lead to.
pub trait Notes {
    /// The notes for what is typed after `[[`, the best first. Past a `#`,
    /// the headings of the note named before it.
    fn matching(&self, typed: &str, cx: &mut App) -> Vec<Suggestion>;
}

/// The texts of the buttons and the lists.
#[derive(Debug, Clone, PartialEq)]
pub struct Texts {
    /// The name of the note for a screen reader.
    pub note: SharedString,
    /// The name of the list of languages.
    pub languages: SharedString,
    /// Code in no language.
    pub plain_text: SharedString,
    /// The name of the buttons of a table.
    pub table: SharedString,
    /// Adds a line above.
    pub row_above: SharedString,
    /// Adds a line below.
    pub row_below: SharedString,
    /// Adds a column on the left.
    pub column_left: SharedString,
    /// Adds a column on the right.
    pub column_right: SharedString,
    /// Opens what takes parts of a table away.
    pub remove: SharedString,
    /// Takes the line away.
    pub delete_row: SharedString,
    /// Takes the column away.
    pub delete_column: SharedString,
    /// Takes the table away.
    pub delete_table: SharedString,
    /// The name of the list of notes.
    pub notes: SharedString,
    /// No note is called that.
    pub no_note: SharedString,
    /// The name of the buttons of a picture.
    pub image: SharedString,
    /// The picture is in its line.
    pub in_text: SharedString,
    /// The picture is on the left, the text beside it.
    pub wrap_left: SharedString,
    /// The picture is on the right, the text beside it.
    pub wrap_right: SharedString,
    /// The picture is alone on its line, in the middle.
    pub centered: SharedString,
    /// The picture is as wide as the text.
    pub full_width: SharedString,
    /// Under the name of a picture that stays on the web.
    pub on_the_web: SharedString,
}

impl Default for Texts {
    fn default() -> Self {
        Self {
            note: "Note text".into(),
            languages: "Code language".into(),
            plain_text: "Plain text".into(),
            table: "Table".into(),
            row_above: "Row above".into(),
            row_below: "Row below".into(),
            column_left: "Column left".into(),
            column_right: "Column right".into(),
            remove: "Remove from the table".into(),
            delete_row: "Delete this row".into(),
            delete_column: "Delete this column".into(),
            delete_table: "Delete the table".into(),
            notes: "Notes to link".into(),
            no_note: "No matching note".into(),
            image: "Image layout".into(),
            in_text: "In the text".into(),
            wrap_left: "Wrap left".into(),
            wrap_right: "Wrap right".into(),
            centered: "Centered".into(),
            full_width: "Full width".into(),
            on_the_web: "Picture from the web, not loaded so the site never learns when this \
                         note is opened"
                .into(),
        }
    }
}

/// A list open over the note.
pub(super) enum Menu {
    /// The languages, for the block of code in this row.
    Languages {
        row: usize,
        chosen: usize,
        scroll: ScrollHandle,
    },
    /// What to take away from a table.
    Remove { chosen: usize },
}

/// The notes a link being typed can lead to.
pub(super) struct Suggest {
    /// Where its `[[` starts.
    from: Place,
    rows: Vec<Suggestion>,
    chosen: usize,
}

/// A key pressed while a list is open.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ListKey {
    Up,
    Down,
    Pick,
    Close,
}

/// What a table loses.
const REMOVE: [fn(&mut Editing) -> bool; 3] = [
    Editing::delete_lines,
    Editing::delete_columns,
    Editing::delete_table,
];

fn round(at: usize, count: usize, down: bool) -> usize {
    if count == 0 {
        0
    } else if down {
        (at + 1) % count
    } else {
        (at + count - 1) % count
    }
}

impl Editor {
    /// Says where the notes a link can lead to are found.
    pub fn set_notes(&mut self, notes: Rc<dyn Notes>) {
        self.notes = Some(notes);
    }

    /// Changes the texts of the buttons and the lists.
    pub fn set_texts(&mut self, texts: Texts, cx: &mut Context<Self>) {
        self.texts = texts;
        cx.notify();
    }

    /// Gives a key to the list that is open. False when none is, or it has no
    /// use for it.
    pub(super) fn list_key(&mut self, key: ListKey, cx: &mut Context<Self>) -> bool {
        cx.notify();
        match &mut self.menu {
            Some(Menu::Languages {
                row,
                chosen,
                scroll,
            }) => {
                let (row, count) = (*row, highlight::LANGUAGES.len() + 1);
                match key {
                    ListKey::Up | ListKey::Down => {
                        *chosen = round(*chosen, count, key == ListKey::Down);
                        scroll.scroll_to_item(*chosen);
                    }
                    ListKey::Pick => {
                        let chosen = *chosen;
                        self.pick_language(row, chosen, cx);
                    }
                    ListKey::Close => self.menu = None,
                }
                return true;
            }
            Some(Menu::Remove { chosen }) => {
                match key {
                    ListKey::Up | ListKey::Down => {
                        *chosen = round(*chosen, REMOVE.len(), key == ListKey::Down);
                    }
                    ListKey::Pick => {
                        let chosen = *chosen;
                        self.pick_removal(chosen, cx);
                    }
                    ListKey::Close => self.menu = None,
                }
                return true;
            }
            None => {}
        }
        let Some(suggest) = &mut self.suggest else {
            return false;
        };
        let count = suggest.rows.len();
        match key {
            ListKey::Close => {
                self.dismissed = Some(suggest.from);
                self.suggest = None;
            }
            _ if count == 0 => return false,
            ListKey::Up | ListKey::Down => {
                suggest.chosen = round(suggest.chosen, count, key == ListKey::Down);
            }
            ListKey::Pick => {
                let chosen = suggest.chosen;
                self.pick_note(chosen, cx);
            }
        }
        true
    }

    /// Opens the list of languages for the block of code in `row`.
    pub(super) fn ask_language(&mut self, row: usize, cx: &mut Context<Self>) {
        let word = self.editing.document().row(row).language.clone();
        let own = highlight::language(&word);
        let known = highlight::LANGUAGES
            .iter()
            .position(|(_, id)| Some(*id) == own);
        let chosen = known.map_or(0, |index| index + 1);
        let scroll = ScrollHandle::new();
        scroll.scroll_to_item(chosen);
        self.menu = Some(Menu::Languages {
            row,
            chosen,
            scroll,
        });
        cx.notify();
    }

    fn pick_language(&mut self, row: usize, chosen: usize, cx: &mut Context<Self>) {
        self.menu = None;
        let id = chosen
            .checked_sub(1)
            .map_or("", |index| highlight::LANGUAGES[index].1);
        self.change(cx, |editing| editing.set_language(row, id));
    }

    fn pick_removal(&mut self, chosen: usize, cx: &mut Context<Self>) {
        self.menu = None;
        self.change(cx, |editing| {
            REMOVE[chosen](editing);
        });
    }

    /// Looks for notes when the caret is after a `[[`.
    pub(super) fn look_for_notes(&mut self, cx: &mut Context<Self>) {
        let was = self.suggest.take();
        let selection = self.editing.selection();
        let head = selection.head;
        let row = self.editing.document().row(head.row);
        let before = &row.rich.text()[..head.at];
        let line = before.rfind('\n').map_or(0, |at| at + 1);
        let open = before[line..].rfind("[[").map(|at| line + at);
        let found = open.filter(|at| {
            let inside = &before[at + 2..];
            selection.is_caret()
                && row.styled()
                && !row.rich.style_after(*at).code
                && !inside.contains("]]")
                && (*at == line || before[..*at].ends_with([' ', '\u{a0}', ATOM, '(', '"']))
        });
        let Some(at) = found else {
            self.dismissed = None;
            return;
        };
        let from = Place { row: head.row, at };
        if self.dismissed == Some(from) {
            return;
        }
        let Some(notes) = self.notes.clone() else {
            return;
        };
        let typed = before[at + 2..].to_owned();
        let rows = match typed.strip_prefix('#') {
            Some(heading) => self.own_headings(heading),
            None => notes.matching(&typed, cx),
        };
        let chosen = was
            .filter(|was| was.from == from && was.rows == rows)
            .map_or(0, |was| was.chosen);
        self.suggest = Some(Suggest { from, rows, chosen });
    }

    /// The headings of this note that have `typed` in them.
    fn own_headings(&self, typed: &str) -> Vec<Suggestion> {
        let wanted = typed.trim().to_lowercase();
        self.editing
            .document()
            .rows()
            .filter(|row| matches!(row.kind, Kind::Heading(_)))
            .map(|row| row.rich.said())
            .filter(|own| own.to_lowercase().contains(&wanted))
            .map(|heading| Suggestion {
                title: String::new(),
                heading,
            })
            .collect()
    }

    fn pick_note(&mut self, chosen: usize, cx: &mut Context<Self>) {
        let Some(suggest) = self.suggest.take() else {
            return;
        };
        // all from the `[[` to the caret goes: only what was typed for it
        let selection = self.editing.selection();
        let head = selection.head;
        if !selection.is_caret() || head.row != suggest.from.row || head.at < suggest.from.at {
            return;
        }
        let Some(note) = suggest.rows.get(chosen) else {
            return;
        };
        let mut rich = Rich::default();
        let heading = if note.heading.is_empty() {
            String::new()
        } else {
            format!("#{}", note.heading)
        };
        rich.push_atom(
            Atom {
                written: format!("[[{}{heading}]]", note.title),
                object: Object::Note {
                    title: note.title.clone(),
                    heading: note.heading.clone(),
                    label: String::new(),
                },
            },
            &Style::default(),
        );
        rich.push(" ", &Style::default());
        self.change(cx, |editing| editing.insert_rich(suggest.from, &rich));
        self.suggest = None;
        // a space typed right after is the one that is there
        self.spaced = Some(self.editing.selection().head);
    }

    /// Everything over the note, placed by what was drawn last.
    pub(super) fn overlays(&self, window: &Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut out = Vec::new();
        if self.focus.is_focused(window) {
            out.extend(self.table_bar(cx));
            out.extend(self.notes_list(cx));
        }
        out.extend(self.languages_list(cx));
        out
    }

    /// A box over the note, its top left at `at`, from the top left of it.
    fn over(&self, id: &'static str, left: Pixels, top: Pixels) -> Stateful<Div> {
        let look = &self.look;
        div()
            .id(id)
            .absolute()
            .left(left)
            .top(top)
            .occlude()
            .cursor(CursorStyle::Arrow)
            .bg(look.code)
            .border_1()
            .border_color(look.line)
            .rounded(look.size / 2.)
            .font_family(look.ui_font.clone())
            .text_size(look.size * 0.875)
            .line_height(look.size * 1.25)
            .text_color(look.text)
    }

    /// A row of a list.
    fn choice(
        &self,
        id: (&'static str, usize),
        text: SharedString,
        chosen: bool,
        cx: &mut Context<Self>,
        pick: impl Fn(&mut Self, &mut Context<Self>) + 'static,
    ) -> Stateful<Div> {
        let look = &self.look;
        div()
            .id(id)
            .role(Role::ListBoxOption)
            .aria_label(text.clone())
            .aria_selected(chosen)
            .px(look.size / 2.)
            .py(look.size / 4.)
            .rounded(look.size / 4.)
            .whitespace_nowrap()
            .overflow_hidden()
            .text_ellipsis()
            .when(chosen, |row| row.bg(look.selection))
            .hover(|row| row.bg(look.selection))
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    pick(this, cx);
                }),
            )
            .child(text)
    }

    fn languages_list(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let Some(Menu::Languages {
            row,
            chosen,
            scroll,
        }) = &self.menu
        else {
            return None;
        };
        let frame = self.frame.as_ref()?;
        let at = frame.language(frame.row(*row)?);
        let unit = self.look.size;
        let (wide, high) = (unit * 11., unit * 17.);
        let corner = at.bottom_right() - frame.bounds.origin;
        let room = frame.bounds.size.height;
        // above the word when there is no room under it
        let top = if corner.y + high > room && corner.y > high {
            corner.y - at.size.height - high
        } else {
            corner.y + unit / 4.
        };
        let names = std::iter::once(self.texts.plain_text.clone())
            .chain(highlight::LANGUAGES.iter().map(|(name, _)| (*name).into()));
        let row = *row;
        let rows: Vec<_> = names
            .enumerate()
            .map(|(index, name)| {
                self.choice(("language", index), name, index == *chosen, cx, {
                    move |this, cx| this.pick_language(row, index, cx)
                })
            })
            .collect();
        let list = self
            .over("languages", (corner.x - wide).max(px(0.)), top.max(px(0.)))
            .role(Role::ListBox)
            .aria_label(self.texts.languages.clone())
            .w(wide)
            .max_h(high)
            .p(unit / 4.)
            .overflow_y_scroll()
            .track_scroll(scroll)
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                this.menu = None;
                cx.notify();
            }))
            .children(rows);
        Some(deferred(list).into_any_element())
    }

    fn notes_list(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let suggest = self.suggest.as_ref()?;
        let frame = self.frame.as_ref()?;
        let unit = self.look.size;
        let at = frame.caret(suggest.from)?;
        #[expect(clippy::cast_precision_loss, reason = "a few rows")]
        let high = unit * (0.5 + 1.75 * suggest.rows.len().clamp(1, 8) as f32);
        let wide = unit * 18.;
        let left = at.left() - frame.bounds.left();
        let under = at.bottom() - frame.bounds.top() + unit * 0.375;
        let top = if under + high > frame.bounds.size.height && at.top() > high {
            at.top() - frame.bounds.top() - high - unit * 0.375
        } else {
            under
        };
        let most = (frame.bounds.size.width - wide).max(px(0.));
        let mut list = self
            .over("notes", left.clamp(px(0.), most), top)
            .role(Role::ListBox)
            .aria_label(self.texts.notes.clone())
            .w(wide)
            .max_h(unit * 14.5)
            .overflow_y_scroll()
            .p(unit / 4.);
        if suggest.rows.is_empty() {
            let text = self.texts.no_note.clone();
            list = list.child(
                div()
                    .px(unit / 2.)
                    .py(unit / 4.)
                    .text_color(self.look.muted)
                    .child(text),
            );
        }
        let rows: Vec<_> = suggest
            .rows
            .iter()
            .enumerate()
            .map(|(index, note)| {
                let text = match (note.title.is_empty(), note.heading.is_empty()) {
                    (_, true) => note.title.clone(),
                    (true, false) => note.heading.clone(),
                    (false, false) => format!("{} \u{203a} {}", note.title, note.heading),
                };
                let chosen = index == suggest.chosen;
                self.choice(("note", index), text.into(), chosen, cx, {
                    move |this, cx| this.pick_note(index, cx)
                })
            })
            .collect();
        Some(deferred(list.children(rows)).into_any_element())
    }

    /// The buttons of the table the caret is in.
    #[expect(
        clippy::too_many_lines,
        reason = "most of it is one button after another"
    )]
    fn table_bar(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let row = self.editing.selection().head.row;
        let cells = self.editing.document().table(row)?;
        self.editing.cells(true)?;
        let frame = self.frame.as_ref()?;
        let table = frame
            .tables
            .iter()
            .find(|table| table.first == cells.start)?;
        let unit = self.look.size;
        let texts = &self.texts;
        let button = |id: &'static str, name: &SharedString, data: &'static [u8]| {
            let look = &self.look;
            div()
                .id(id)
                .role(Role::Button)
                .aria_label(name.clone())
                .size(unit * 1.875)
                .flex()
                .items_center()
                .justify_center()
                .rounded(unit / 4.)
                .hover(|button| button.bg(look.selection))
                .child(svg().data(data).size(unit).text_color(look.text))
        };
        let press = |button: Stateful<Div>, cx: &mut Context<Self>, side: Side| {
            button.on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.menu = None;
                    this.change(cx, |editing| {
                        editing.add(side);
                    });
                }),
            )
        };
        let rule = || {
            div()
                .w(px(1.))
                .h(unit * 1.125)
                .mx(unit / 8.)
                .bg(self.look.line)
        };
        let add = [
            press(
                button("above", &texts.row_above, icon!("between-horizontal-start")),
                cx,
                Side::Above,
            ),
            press(
                button("below", &texts.row_below, icon!("between-horizontal-end")),
                cx,
                Side::Below,
            ),
            press(
                button("left", &texts.column_left, icon!("between-vertical-start")),
                cx,
                Side::Left,
            ),
            press(
                button("right", &texts.column_right, icon!("between-vertical-end")),
                cx,
                Side::Right,
            ),
        ];
        let remove = button("remove", &texts.remove, icon!("trash-2")).on_mouse_down(
            gpui::MouseButton::Left,
            cx.listener(|this, _, _, cx| {
                cx.stop_propagation();
                this.menu = match this.menu {
                    Some(Menu::Remove { .. }) => None,
                    _ => Some(Menu::Remove { chosen: 0 }),
                };
                cx.notify();
            }),
        );
        let bar_wide = unit * (1.875 * 5. + 0.125 * 8.) + px(3.);
        let bar_high = unit * 2.125 + px(2.);
        let seen = table.seen;
        let first = table.layout.lines[table.lines.start].0;
        let (last, height) = table.layout.lines[table.lines.end - 1];
        let edge = (table.origin.x + table.layout.width).min(seen.right());
        let above = table.origin.y + first - bar_high - unit * 0.375;
        // over the table, or under it when that is out of sight
        let y = if above >= frame.bounds.top() {
            above
        } else {
            let under = table.origin.y + last + height + unit / 4.;
            under.min(frame.bounds.bottom() - bar_high)
        };
        let at = point(edge - bar_wide, y) - frame.bounds.origin;
        let mut bar = self
            .over("table", at.x.max(px(0.)), at.y)
            .role(Role::Toolbar)
            .aria_label(texts.table.clone())
            .p(unit / 8.)
            .flex()
            .items_center()
            .gap(unit / 8.)
            .children(add)
            .child(rule())
            .child(remove);
        if let Some(Menu::Remove { chosen }) = &self.menu {
            bar = bar.child(self.removals(*chosen, bar_high, cx));
        }
        Some(deferred(bar).into_any_element())
    }

    fn removals(&self, chosen: usize, down: Pixels, cx: &mut Context<Self>) -> impl IntoElement {
        let unit = self.look.size;
        let texts = &self.texts;
        let names = [&texts.delete_row, &texts.delete_column, &texts.delete_table];
        let rows: Vec<_> = names
            .into_iter()
            .enumerate()
            .map(|(index, name)| {
                let own = index == chosen;
                self.choice(
                    ("removal", index),
                    name.clone(),
                    own,
                    cx,
                    move |this, cx| {
                        this.pick_removal(index, cx);
                    },
                )
            })
            .collect();
        self.over("removals", px(0.), down)
            .role(Role::ListBox)
            .aria_label(texts.remove.clone())
            .p(unit / 4.)
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                this.menu = None;
                cx.notify();
            }))
            .children(rows)
    }
}
