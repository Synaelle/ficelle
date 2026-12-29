// SPDX-License-Identifier: AGPL-3.0-or-later

//! The list of notes, with its search and its order.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::rc::Rc;

use app_core::clock::{Clock, SystemClock};
use app_core::id::NoteId;
use app_core::model::{MATCH_END, MATCH_START, NoteSort, NoteSummary, SearchHit};
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::{
    AnyElement, App, Context, Entity, FocusHandle, Focusable, FontWeight, HighlightStyle,
    KeyDownEvent, MouseButton, MouseDownEvent, PathPromptOptions, Pixels, Point, Role,
    ScrollStrategy, SharedString, StyledText, Task, TestSupportExt as _, Window, div, point,
    prelude::*, uniform_list,
};
use gpui_kit::{UniformListScrollHandle, WeakFocusHandle};

use crate::dialogs::ask;
use crate::icons::{Icon, icon};
use crate::look::{s, scaled, skin};
use crate::menus::{self, Item, row};
use crate::motion;
use crate::move_to;
use crate::settings::{self, Scope, prefs};
use crate::settings_window::{self, Section};
use crate::sidebar::{Carried, DraggedNote, menu_key};
use crate::sync::Standing;
use crate::sync::state::{syncing, trouble};
use crate::text::{count, fill, t};
use crate::ui::{button, icon_button, search_field};
use crate::when::when;
use crate::workspace::{Workspace, key, leaf, name_of, parent, path_said};

/// The height of a row, the same for each: a list of thousands draws only
/// those in sight.
const ROW: f32 = 58.;

const SORTS: [(NoteSort, &str); 4] = [
    (NoteSort::FolderAsc, "list.sortFolder"),
    (NoteSort::UpdatedDesc, "list.sortUpdated"),
    (NoteSort::CreatedDesc, "list.sortCreated"),
    (NoteSort::TitleAsc, "list.sortTitle"),
];

pub struct NoteList {
    workspace: Entity<Workspace>,
    search: Entity<InputState>,
    /// What the workspace was last looked for. What an input method is
    /// composing is in the field alone, and stays there.
    asked: String,
    /// What the empty search field says.
    hint: SharedString,
    /// What had the keys before the search took them: Escape gives them back.
    before: Option<WeakFocusHandle>,
    rows: FocusHandle,
    scroll: UniformListScrollHandle,
    /// The row last reached with the keys or a click, and where it was: one
    /// that is gone leaves its place to the next.
    cursor: Option<(NoteId, usize)>,
    /// What the list shows: another one starts at its top.
    place: Place,
    /// The window is too narrow for the folders: the title opens them.
    pub narrow: bool,
    listed: RefCell<Option<Listed>>,
    moves: Moves,
    settling: Task<()>,
}

/// What moved in the list the last time it changed.
#[derive(Default)]
struct Moves {
    /// The list before, and what it showed.
    before: Option<(Place, Rc<[NoteId]>)>,
    /// Tells each time apart.
    turn: usize,
    /// The rows that moved, by how many places, down or up.
    from: HashMap<NoteId, f32>,
    new: HashSet<NoteId>,
}

/// A list: whose notes, in which order, for which search.
type Place = (Scope, NoteSort, Option<String>);

/// A row that moved further than this comes from this far.
const FURTHEST: usize = 3;

impl Moves {
    /// Looks at what the list has now. Only the same list moves: another
    /// folder, order or search is there at once, and so are search results.
    /// True when something starts to move.
    fn follow(&mut self, place: &Place, ids: &Rc<[NoteId]>, lively: bool) -> bool {
        if let Some((old, before)) = &mut self.before
            && old == place
            && (Rc::ptr_eq(before, ids) || **before == **ids)
        {
            // read again, and what moves goes on
            *before = ids.clone();
            return false;
        }
        let before = self.before.replace((place.clone(), ids.clone()));
        let same = before.filter(|(old, before)| {
            lively && old == place && place.2.is_none() && !before.is_empty()
        });
        self.from.clear();
        self.new.clear();
        let Some((_, before)) = same else {
            return false;
        };
        let was: HashMap<_, _> = before.iter().zip(0..).collect();
        self.turn = motion::turn();
        for (now, id) in ids.iter().enumerate() {
            match was.get(id) {
                Some(&old) if old != now => {
                    let by = old.abs_diff(now).min(FURTHEST);
                    #[expect(clippy::cast_precision_loss, reason = "a few rows")]
                    let by = if old > now { by as f32 } else { -(by as f32) };
                    self.from.insert(*id, by);
                }
                Some(_) => {}
                None => {
                    self.new.insert(*id);
                }
            }
        }
        !self.from.is_empty() || !self.new.is_empty()
    }
}

/// The list in its order, and what it was made of.
#[derive(Clone)]
struct Listed {
    from: Rc<[NoteSummary]>,
    hits: Option<Rc<[SearchHit]>>,
    /// The open note, when it goes first.
    first: Option<NoteId>,
    notes: Rc<[NoteSummary]>,
    ids: Rc<[NoteId]>,
}

/// What a row says.
#[derive(Clone)]
struct Said {
    id: NoteId,
    name: SharedString,
    line: SharedString,
    /// The parts of the line that match the search.
    marks: Vec<Range<usize>>,
    /// The line is said by the app, not by the note.
    blank: bool,
    date: Option<SharedString>,
    pinned: bool,
    conflicted: bool,
}

/// A line of what was found, and where the matches are in it.
fn found_line(snippet: &str) -> (String, Vec<Range<usize>>) {
    let mut line = String::with_capacity(snippet.len());
    let mut marks = Vec::new();
    let mut from = None;
    for letter in snippet.chars() {
        match letter {
            MATCH_START => from = Some(line.len()),
            MATCH_END => marks.extend(from.take().map(|from| from..line.len())),
            // the row has one line
            '\n' => line.push(' '),
            letter => line.push(letter),
        }
    }
    (line, marks)
}

impl NoteList {
    pub fn new(workspace: Entity<Workspace>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx));
        cx.subscribe_in(
            &search,
            window,
            |this, field, event, window, cx| match event {
                InputEvent::Change => {
                    let typed = field.read(cx).value();
                    this.asked = typed.to_string();
                    this.workspace.update(cx, |workspace, cx| {
                        if workspace.query != *typed {
                            workspace.search(&typed, cx);
                        }
                    });
                }
                InputEvent::PressEnter { .. } => this.enter_list(window, cx),
                _ => {}
            },
        )
        .detach();
        cx.observe_in(&workspace, window, |this, workspace, window, cx| {
            // the search ended by itself, in another folder
            let query = workspace.read(cx).query.clone();
            if this.asked != query {
                this.asked.clone_from(&query);
                this.search
                    .update(cx, |field, cx| field.set_value(query, window, cx));
            }
            this.follow(cx);
            cx.notify();
        })
        .detach();
        let mut said = None;
        cx.observe(&syncing(cx), move |_, syncing, cx| {
            let now = trouble(syncing.read(cx));
            if said != now {
                said = now;
                cx.notify();
            }
        })
        .detach();
        Self {
            workspace,
            search,
            asked: String::new(),
            hint: SharedString::default(),
            listed: RefCell::default(),
            before: None,
            rows: cx.focus_handle(),
            scroll: UniformListScrollHandle::new(),
            cursor: None,
            place: (Scope::All, NoteSort::UpdatedDesc, None),
            narrow: false,
            moves: Moves::default(),
            settling: Task::ready(()),
        }
    }

    /// Another list starts at its top, the same one keeps its place.
    fn follow(&mut self, cx: &App) {
        let workspace = self.workspace.read(cx);
        let query = workspace.hits.is_some().then(|| workspace.query.clone());
        let place = (workspace.scope, prefs(cx).sort, query);
        if self.place != place {
            self.place = place;
            self.cursor = None;
            self.scroll.scroll_to_item_strict(0, ScrollStrategy::Top);
        }
    }

    /// Puts the keys on the rows.
    pub fn focus_rows(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.rows.focus(window, cx);
    }

    /// Puts the keys in the search, its words selected.
    pub fn focus_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let field = self.search.focus_handle(cx);
        if !field.is_focused(window) {
            self.before = window.focused(cx).map(|focus| focus.downgrade());
            field.focus(window, cx);
        }
        window.defer(cx, move |window, cx| {
            field.dispatch_action(&gpui_kit::component::input::SelectAll, window, cx);
        });
    }

    fn end_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.workspace
            .update(cx, |workspace, cx| workspace.search("", cx));
        self.search
            .update(cx, |field, cx| field.set_value("", window, cx));
        let before = self.before.take().and_then(|focus| focus.upgrade());
        before
            .unwrap_or_else(|| self.rows.clone())
            .focus(window, cx);
    }

    // --- the rows

    fn ids(&self, cx: &App) -> Rc<[NoteId]> {
        self.listed(cx).ids
    }

    /// The notes as they are listed: the open one first when asked for. Kept
    /// from one frame to the next, a list can have thousands.
    fn listed(&self, cx: &App) -> Listed {
        let workspace = self.workspace.read(cx);
        let open = workspace.current.as_ref().map(|note| note.id);
        let first = open.filter(|_| prefs(cx).open_note_first);
        let mut kept = self.listed.borrow_mut();
        if let Some(kept) = kept.as_ref().filter(|kept| {
            let hits = match (&kept.hits, &workspace.hits) {
                (Some(kept), Some(now)) => Rc::ptr_eq(kept, now),
                (kept, now) => kept.is_none() && now.is_none(),
            };
            hits && kept.first == first && Rc::ptr_eq(&kept.from, &workspace.notes)
        }) {
            return kept.clone();
        }
        let at = first.and_then(|id| workspace.notes.iter().position(|note| note.id == id));
        let notes = match at {
            Some(at) if at > 0 => {
                let mut notes = workspace.notes.to_vec();
                notes[..=at].rotate_right(1);
                notes.into()
            }
            _ => workspace.notes.clone(),
        };
        let ids = match &workspace.hits {
            Some(hits) => hits.iter().map(|hit| hit.note_id).collect(),
            None => notes.iter().map(|note| note.id).collect(),
        };
        let listed = Listed {
            from: workspace.notes.clone(),
            hits: workspace.hits.clone(),
            first,
            notes,
            ids,
        };
        *kept = Some(listed.clone());
        listed
    }

    /// The row the keys are on: the cursor's, the one in the place of a note
    /// that is gone, the open note's, or the first.
    fn at(&self, ids: &[NoteId], cx: &App) -> usize {
        let open = self.workspace.read(cx).current.as_ref().map(|note| note.id);
        let find = |id: NoteId| ids.iter().position(|own| *own == id);
        self.cursor
            .and_then(|(id, at)| find(id).or(Some(at.min(ids.len().saturating_sub(1)))))
            .or_else(|| open.and_then(find))
            .unwrap_or(0)
    }

    fn go(&mut self, to: usize, ids: &[NoteId], cx: &mut Context<Self>) {
        let to = to.min(ids.len().saturating_sub(1));
        self.cursor = ids.get(to).map(|id| (*id, to));
        self.scroll.scroll_to_item(to, ScrollStrategy::Nearest);
        cx.notify();
    }

    fn enter_list(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let ids = self.ids(cx);
        if !ids.is_empty() {
            self.go(0, &ids, cx);
            self.rows.focus(window, cx);
        }
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let ids = self.ids(cx);
        if ids.is_empty() {
            return;
        }
        let at = self.at(&ids, cx);
        if menu_key(event) {
            let place = self.place_of_row(at, cx);
            self.menu(ids[at], place, window, cx);
            return cx.stop_propagation();
        }
        let held = event.keystroke.modifiers;
        if held.control || held.alt || held.shift || held.platform {
            return;
        }
        let page = self.page(cx);
        let to = match event.keystroke.key.as_str() {
            "down" => at + 1,
            "up" => at.saturating_sub(1),
            "home" => 0,
            "end" => ids.len() - 1,
            "pagedown" => at + page,
            "pageup" => at.saturating_sub(page),
            // on a button of the row they are its own
            "enter" | "space" if self.rows.is_focused(window) => {
                self.pick(ids[at], cx);
                return cx.stop_propagation();
            }
            _ => return,
        };
        self.go(to, &ids, cx);
        cx.stop_propagation();
    }

    /// The rows that fit in sight, less one.
    fn page(&self, cx: &App) -> usize {
        let high = self.scroll.0.borrow().base_handle.bounds().size.height;
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "a screen has few rows"
        )]
        let rows = (high / scaled(ROW, cx)) as usize;
        rows.saturating_sub(1).max(1)
    }

    fn place_of_row(&self, at: usize, cx: &App) -> Point<Pixels> {
        let handle = self.scroll.0.borrow().base_handle.clone();
        let bounds = handle.bounds();
        #[expect(clippy::cast_precision_loss, reason = "a list is not that long")]
        let down = scaled(ROW, cx) * (at as f32 + 0.6) + handle.offset().y;
        let down = down.clamp(gpui_kit::px(0.), bounds.size.height);
        bounds.origin + point(scaled(24., cx), down)
    }

    fn pick(&mut self, id: NoteId, cx: &mut Context<Self>) {
        let ids = self.ids(cx);
        self.cursor = ids.iter().position(|own| *own == id).map(|at| (id, at));
        self.workspace.update(cx, |workspace, cx| {
            if workspace.hits.is_some() {
                workspace.open_found(id, cx);
            } else {
                workspace.open(Some(id), cx);
            }
        });
    }

    fn pick_in_window(&mut self, id: NoteId, cx: &mut Context<Self>) {
        self.workspace
            .update(cx, |workspace, cx| workspace.open_in_window(id, cx));
    }

    fn menu(&mut self, id: NoteId, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let workspace = self.workspace.read(cx);
        // a result has no menu, it is a way to its note
        if workspace.hits.is_some() {
            return;
        }
        let Some(note) = workspace.notes.iter().find(|note| note.id == id) else {
            return;
        };
        let (pinned, folders) = (note.pinned, note.tags.clone());
        let own = self.workspace.clone();
        let act = |run: fn(&mut Workspace, NoteId, &mut Context<Workspace>)| {
            let own = own.clone();
            move |_: &mut Window, cx: &mut App| {
                own.update(cx, |workspace, cx| run(workspace, id, cx));
            }
        };
        let items: Vec<Item> = if workspace.scope == Scope::Trash {
            let purge = purge(self.workspace.clone(), id);
            vec![
                row(t("list.restore"), act(Workspace::restore))
                    .icon(Icon::Restore)
                    .into(),
                row(t("list.purge"), purge).icon(Icon::Trash).into(),
            ]
        } else {
            let pin = if pinned {
                t("note.unpin")
            } else {
                t("note.pin")
            };
            let moving = self.workspace.clone();
            vec![
                row(t("menu.open"), act(|w, id, cx| w.open(Some(id), cx)))
                    .icon(Icon::Markdown)
                    .into(),
                row(t("menu.openInWindow"), act(Workspace::open_in_window))
                    .icon(Icon::Window)
                    .into(),
                row(pin, {
                    let own = own.clone();
                    move |_, cx| own.update(cx, |w, cx| w.set_pinned(id, !pinned, cx))
                })
                .icon(Icon::Pin)
                .into(),
                row(t("note.moveTo"), move |window, cx| {
                    move_to::open(moving.clone(), id, folders.clone(), at, window, cx);
                })
                .icon(Icon::Move)
                .into(),
                Item::Line,
                row(t("note.trash"), act(Workspace::trash))
                    .icon(Icon::Trash)
                    .into(),
            ]
        };
        menus::open_at(format!("note-{id}"), at, items, window, cx);
        cx.notify();
    }

    fn of_note(&self, note: &NoteSummary, cx: &App) -> Said {
        let line = note.snippet.trim();
        // a note called by its only line has nothing more to show, which is
        // not the same as no text
        let blank = line.is_empty() && note.first_line.is_empty();
        Said {
            id: note.id,
            name: name_of(&note.title, &note.first_line),
            line: if blank {
                t("list.noText")
            } else {
                line.to_owned().into()
            },
            marks: Vec::new(),
            blank,
            date: Some(when(note.updated_at, SystemClock.now(), prefs(cx).clock)),
            pinned: note.pinned,
            conflicted: self.workspace.read(cx).conflicted.contains(&note.id),
        }
    }

    fn of_hit(hit: &SearchHit) -> Said {
        let (line, marks) = found_line(&hit.snippet);
        let blank = line.trim().is_empty();
        Said {
            id: hit.note_id,
            name: name_of(&hit.title, &hit.first_line),
            line: if blank { t("list.noText") } else { line.into() },
            marks: if blank { Vec::new() } else { marks },
            blank,
            date: None,
            pinned: false,
            conflicted: false,
        }
    }

    fn row(
        &self,
        at: usize,
        total: usize,
        said: &Said,
        cursor: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let look = skin(cx).clone();
        let workspace = self.workspace.read(cx);
        let id = said.id;
        let open = workspace.current.as_ref().is_some_and(|note| note.id == id)
            || workspace.in_window == Some(id);
        let trash = workspace.scope == Scope::Trash && workspace.hits.is_none();
        let menu = menus::open_for(&format!("note-{id}"), cx);
        let marks = said.marks.iter().map(|mark| {
            let style = HighlightStyle {
                color: Some(look.link),
                font_weight: Some(FontWeight::SEMIBOLD),
                ..HighlightStyle::default()
            };
            (mark.clone(), style)
        });
        let line = div()
            .truncate()
            .text_size(s(13.))
            .text_color(look.muted)
            .when(said.blank, gpui_kit::Styled::italic)
            .child(StyledText::new(said.line.clone()).with_highlights(marks));
        let title = div()
            .flex()
            .items_center()
            .gap(s(4.))
            .min_w_0()
            .flex_1()
            .font_weight(FontWeight::SEMIBOLD)
            .when(said.pinned, |this| {
                this.child(div().text_color(look.link).child(icon(Icon::Pin, s(14.))))
            })
            .when(said.conflicted, |this| {
                this.child(
                    div()
                        .text_color(look.warning)
                        .child(icon(Icon::Conflict, s(14.))),
                )
            })
            .child(div().min_w_0().truncate().child(said.name.clone()));
        let mut name = said.name.to_string();
        for (on, text) in [
            (said.pinned, "note.pinned"),
            (said.conflicted, "conflict.conflicted"),
        ] {
            if on {
                name = format!("{name}, {}", t(text));
            }
        }
        let drawn = div()
            .id(SharedString::from(format!("row-{id}")))
            .test_support()
            .role(Role::ListItem)
            .aria_label(name)
            .aria_selected(open)
            .aria_position_in_set(at + 1)
            .aria_size_of_set(total)
            .when(
                cursor,
                gpui_kit::StatefulInteractiveElement::aria_active_descendant,
            )
            .size_full()
            .flex()
            .flex_col()
            .justify_center()
            .gap(s(2.))
            .px(s(8.))
            .rounded(s(4.))
            .border_1()
            .border_color(if cursor {
                look.accent
            } else {
                gpui_kit::transparent_black()
            })
            .cursor_pointer()
            .map(|this| {
                if open || menu {
                    this.bg(look.selection)
                } else {
                    this.hover(|this| this.bg(look.hover))
                }
            })
            .child(
                div()
                    .flex()
                    .items_baseline()
                    .gap(s(8.))
                    .child(title)
                    .children(said.date.clone().filter(|_| !trash).map(|date| {
                        div()
                            .flex_none()
                            .text_size(s(12.))
                            .text_color(look.muted)
                            .child(date)
                    })),
            )
            .child(line)
            .on_click(
                cx.listener(move |this, event: &gpui_kit::ClickEvent, _, cx| {
                    if event.modifiers().control && !trash {
                        this.pick_in_window(id, cx);
                    } else {
                        this.pick(id, cx);
                    }
                }),
            )
            .when(!trash, |this| {
                this.on_mouse_down(
                    MouseButton::Middle,
                    cx.listener(move |this, _, _, cx| this.pick_in_window(id, cx)),
                )
            })
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    this.menu(id, event.position, window, cx);
                }),
            );
        let drawn = if trash {
            drawn.pr(s(80.))
        } else {
            let carried = DraggedNote {
                id,
                name: said.name.clone(),
            };
            drawn.on_drag(carried, |note, _, _, cx| {
                let name = note.name.clone();
                cx.new(|_| Carried(name))
            })
        };
        div()
            .relative()
            .w_full()
            .h(s(ROW))
            .px(s(8.))
            .child(drawn)
            .when(trash, |this| this.child(self.trash_buttons(id, cx)))
            .map(|row| self.moved(row, id, cx))
    }

    /// A row on its way from where it was, or just come.
    fn moved(&self, row: gpui_kit::Div, id: NoteId, cx: &App) -> AnyElement {
        let name = SharedString::from(format!("moved-{id}-{}", self.moves.turn));
        if let Some(by) = self.moves.from.get(&id) {
            return motion::moved_row(row, name, scaled(ROW, cx) * *by).into_any_element();
        }
        if self.moves.new.contains(&id) {
            return motion::arrives(row, name, motion::NEW_ROW, cx).into_any_element();
        }
        row.into_any_element()
    }

    /// Two small buttons on the right of a note in the trash.
    fn trash_buttons(&self, id: NoteId, cx: &Context<Self>) -> impl IntoElement {
        div()
            .absolute()
            .top_0()
            .bottom_0()
            .right(s(12.))
            .flex()
            .items_center()
            .child(
                icon_button(
                    SharedString::from(format!("restore-{id}")),
                    Icon::Restore,
                    t("list.restore"),
                )
                .on_press(cx.listener(move |this, _, _, cx| {
                    this.workspace
                        .update(cx, |workspace, cx| workspace.restore(id, cx));
                })),
            )
            .child(
                icon_button(
                    SharedString::from(format!("purge-{id}")),
                    Icon::Trash,
                    t("list.purge"),
                )
                .on_press({
                    let purge = purge(self.workspace.clone(), id);
                    move |_, window, cx| purge(window, cx)
                }),
            )
    }

    // --- around the rows

    fn title(&self, cx: &App) -> (SharedString, SharedString) {
        let workspace = self.workspace.read(cx);
        if let Some(folder) = workspace.shown_folder() {
            let over = parent(&folder.name);
            let over = if over.is_empty() {
                SharedString::default()
            } else {
                format!("{} › ", path_said(over)).into()
            };
            return (over, leaf(&folder.name).to_owned().into());
        }
        let name = match workspace.scope {
            Scope::Untagged => "sidebar.unfiled",
            Scope::Trash => "sidebar.trash",
            _ => "sidebar.allNotes",
        };
        (SharedString::default(), t(name))
    }

    fn header(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let look = skin(cx).clone();
        let workspace = self.workspace.read(cx);
        let trash = workspace.scope == Scope::Trash;
        let everywhere = workspace.hits.is_some() && !workspace.scoped(prefs(cx).scoped_search);
        let in_folder = matches!(workspace.scope, Scope::Tag { .. });
        let any = !workspace.notes.is_empty();
        let (over, name) = if everywhere {
            (SharedString::default(), t("list.found"))
        } else {
            self.title(cx)
        };
        let title = div()
            .id("list-title")
            .test_support()
            .role(Role::Heading)
            .aria_label(format!("{over}{name}"))
            .flex()
            .flex_1()
            .min_w_0()
            .items_baseline()
            .text_size(s(20.))
            .child(
                div()
                    .min_w_0()
                    .flex_shrink(1.)
                    .truncate()
                    .text_color(look.muted)
                    .child(over),
            )
            .child(
                div()
                    .flex_none()
                    .max_w_full()
                    .truncate()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(name),
            );
        let title = if self.narrow && !everywhere {
            title
                .cursor_pointer()
                .tab_index(0)
                .focus_visible(|this| this.text_color(look.link))
                .on_click(cx.listener(|_, _, _, cx| cx.emit(OpenFolders)))
                .child(
                    div()
                        .pl(s(8.))
                        .text_color(look.muted)
                        .child(icon(Icon::Down, s(18.))),
                )
        } else {
            title
        };
        let clear = (in_folder && !everywhere && !self.narrow).then(|| {
            icon_button("leave-folder", Icon::Close, t("list.clearFilter"))
                .small(24., 14.)
                .on_press(cx.listener(|this, _, _, cx| {
                    this.workspace
                        .update(cx, |workspace, cx| workspace.set_scope(Scope::Untagged, cx));
                }))
        });
        // the row that opens them is away with the folders
        let gear = self.narrow.then(|| {
            icon_button("settings-gear", Icon::Settings, t("sidebar.settings"))
                .on_press(|_, window, cx| settings_window::open(None, window, cx))
        });
        // only when someone has to look at it: a line that changes with each
        // round would flicker
        let sign = trouble(syncing(cx).read(cx)).map(|(state, said)| {
            let drawn = if state == Standing::Offline {
                Icon::Offline
            } else {
                Icon::Conflict
            };
            icon_button("sync-trouble", drawn, said)
                .on_press(|_, window, cx| settings_window::open(Some(Section::Sync), window, cx))
        });
        let actions = div()
            .flex()
            .flex_none()
            .gap(s(4.))
            .children(sign)
            .children(gear);
        let actions = if trash {
            actions.when(any, |this| {
                this.child(
                    button("empty-trash", t("list.emptyTrash"))
                        .icon(Icon::Trash)
                        .on_press(cx.listener(|this, _, window, cx| this.empty_trash(window, cx))),
                )
            })
        } else {
            actions
                .child(
                    icon_button("import", Icon::Markdown, t("list.import"))
                        .on_press(cx.listener(|this, _, _, cx| this.import(cx))),
                )
                .child(
                    icon_button("new-note", Icon::NewNote, t("list.newNote"))
                        .accent()
                        .key(crate::keys::said("newNote", cx))
                        .on_press(cx.listener(|this, _, _, cx| {
                            this.workspace
                                .update(cx, |workspace, cx| workspace.create("", cx));
                        })),
                )
        };
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(s(8.))
            .min_h(s(52.))
            .pt(s(12.))
            .pb(s(8.))
            .pl(s(16.))
            .pr(s(8.))
            .child(title)
            .children(clear)
            .child(actions)
    }

    fn empty_trash(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let own = self.workspace.clone();
        ask(
            t("list.confirmEmptyTrash"),
            t("list.emptyTrash"),
            true,
            window,
            cx,
            move |_, cx| own.update(cx, Workspace::empty_trash),
        );
    }

    fn import(&mut self, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some(t("list.import")),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(files))) = picked.await {
                let _ = this.update(cx, |this, cx| {
                    this.workspace
                        .update(cx, |workspace, cx| workspace.import(&files, cx));
                });
            }
        })
        .detach();
    }

    fn sort_menu(
        &mut self,
        at: gpui_kit::Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let now = prefs(cx).sort;
        let rows = SORTS.map(|(sort, name)| {
            let own = self.workspace.clone();
            row(t(name), move |_, cx| {
                settings::change(cx, |prefs| prefs.sort = sort);
                own.update(cx, Workspace::refresh_notes);
            })
            .checked(sort == now)
            .into()
        });
        menus::open_under("sort", at, rows.into(), window, cx);
        cx.notify();
    }

    fn tools(
        &mut self,
        searching: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let look = skin(cx).clone();
        let workspace = self.workspace.read(cx);
        let name = match workspace.shown_folder() {
            _ if !workspace.scoped(prefs(cx).scoped_search) => t("list.search"),
            Some(folder) => fill("list.searchIn", &[("name", leaf(&folder.name))]),
            None => t("list.searchUnfiled"),
        };
        if self.hint != name {
            self.hint = name.clone();
            self.search.update(cx, |field, cx| {
                field.set_placeholder(name.clone(), window, cx);
            });
        }
        let now = prefs(cx).sort;
        let sort = SORTS.iter().find(|(sort, _)| *sort == now);
        let sort = sort.map_or_else(SharedString::default, |(_, name)| t(name));
        let own = cx.entity();
        let (place, sorter) = crate::ui::placed(
            div()
                .id("sort")
                .test_support()
                .role(Role::ComboBox)
                .aria_label(format!("{}, {sort}", t("list.sort")))
                .aria_expanded(menus::open_for("sort", cx)),
        );
        let sorter = sorter
            .tab_index(0)
            .flex()
            .flex_none()
            .items_center()
            .gap(s(8.))
            .h(s(36.))
            .max_w(s(140.))
            .px(s(8.))
            .rounded(s(4.))
            .border_1()
            .border_color(look.edge)
            .bg(look.surface)
            .text_color(look.muted)
            .cursor_pointer()
            .focus_visible(|this| this.border_color(look.accent))
            .on_click(move |_, window, cx| {
                own.update(cx, |this, cx| this.sort_menu(place.get(), window, cx));
            })
            .child(div().min_w_0().truncate().child(sort))
            .child(icon(Icon::Down, s(14.)));
        div()
            .flex()
            .flex_none()
            .gap(s(8.))
            .px(s(16.))
            .pb(s(8.))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                let field = this.search.focus_handle(cx).is_focused(window);
                match event.keystroke.key.as_str() {
                    "escape" if field => this.end_search(window, cx),
                    "down" if field => this.enter_list(window, cx),
                    _ => return,
                }
                cx.stop_propagation();
            }))
            .child(
                search_field(
                    "clear-search",
                    &self.search,
                    name,
                    t("list.clearSearch"),
                    window,
                    cx,
                )
                .flex_1()
                .min_w_0(),
            )
            .when(!searching, |this| this.child(sorter))
    }

    fn nothing(&self, searching: bool, cx: &mut Context<Self>) -> AnyElement {
        let workspace = self.workspace.read(cx);
        let scope = workspace.scope;
        let first = workspace.tags.is_empty();
        let said = match scope {
            _ if searching => "list.noResults",
            Scope::Trash => "list.trashEmpty",
            Scope::Untagged => "list.unfiledEmpty",
            _ => "list.empty",
        };
        let writes = !searching && scope != Scope::Trash;
        div()
            .flex()
            .flex_col()
            .items_center()
            .gap(s(12.))
            .px(s(12.))
            .py(s(32.))
            .text_center()
            .text_color(skin(cx).muted)
            .child(t(said))
            .when(writes, |this| {
                this.child(
                    button("first-note", t("list.newNote"))
                        .icon(Icon::NewNote)
                        .on_press(cx.listener(|this, _, _, cx| {
                            this.workspace
                                .update(cx, |workspace, cx| workspace.create("", cx));
                        })),
                )
            })
            // no note and no folder yet: where the notes are
            .when(writes && first, |this| this.child(t("list.firstStart")))
            .into_any_element()
    }
}

/// Asks before a note is deleted for good.
fn purge(workspace: Entity<Workspace>, id: NoteId) -> impl Fn(&mut Window, &mut App) + 'static {
    move |window, cx| {
        let own = workspace.clone();
        ask(
            t("list.confirmPurge"),
            t("list.purge"),
            true,
            window,
            cx,
            move |_, cx| own.update(cx, |workspace, cx| workspace.purge(id, cx)),
        );
    }
}

/// The title was pressed, in a window too narrow for the folders.
pub struct OpenFolders;

impl gpui_kit::EventEmitter<OpenFolders> for NoteList {}

impl Render for NoteList {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = skin(cx).clone();
        let workspace = self.workspace.read(cx);
        let hits = workspace.hits.clone();
        let searching = hits.is_some();
        let trash = workspace.scope == Scope::Trash;
        let more = workspace.more_hits;
        let holding = workspace
            .shown_folder()
            .is_some_and(|folder| workspace.holding().contains(&key(&folder.name)));
        let Listed { notes, ids, .. } = self.listed(cx);
        if self.moves.follow(&self.place, &ids, look.lively) {
            // a row that is scrolled to later has moved already
            self.settling = cx.spawn(async move |this, cx| {
                cx.background_executor().timer(motion::MOVED_ROW).await;
                let _ = this.update(cx, |this, cx| {
                    this.moves.from.clear();
                    this.moves.new.clear();
                    cx.notify();
                });
            });
        }
        let total = hits.as_ref().map_or(notes.len(), |hits| hits.len());
        let focused = self.rows.is_focused(window) && window.last_input_was_keyboard();
        let cursor = self.at(&ids, cx);
        let under = if searching {
            None
        } else if trash {
            Some(t("list.trashKept"))
        } else {
            holding.then(|| count("list.withInside", total, &[]))
        };
        let rows = uniform_list(
            "rows",
            total,
            cx.processor(move |this, range: Range<usize>, _, cx| {
                range
                    .filter_map(|at| {
                        let said = match &hits {
                            Some(hits) => Self::of_hit(hits.get(at)?),
                            None => this.of_note(notes.get(at)?, cx),
                        };
                        Some(this.row(at, total, &said, focused && at == cursor, cx))
                    })
                    .collect::<Vec<_>>()
            }),
        )
        .track_scroll(&self.scroll)
        .size_full();
        let list = div()
            .id("notes")
            .test_support()
            .role(Role::List)
            .aria_label(t("list.label"))
            .track_focus(&self.rows)
            .tab_index(0)
            .relative()
            .flex_1()
            .min_h_0()
            .on_key_down(cx.listener(Self::key))
            .map(|this| {
                if total == 0 {
                    this.child(self.nothing(searching, cx))
                } else {
                    this.child(rows).vertical_scrollbar(&self.scroll)
                }
            });
        let counted = if searching && more {
            count("list.countMore", total, &[])
        } else {
            count("list.count", total, &[])
        };
        div()
            .id("list")
            .test_support()
            .size_full()
            .flex()
            .flex_col()
            .bg(look.bg)
            .text_size(s(14.))
            .child(self.header(cx))
            .children(under.map(|text| {
                div()
                    .flex_none()
                    .px(s(16.))
                    .pb(s(8.))
                    .text_size(s(12.))
                    .text_color(look.muted)
                    .child(text)
            }))
            .child(self.tools(searching, window, cx))
            .child(list)
            .child(
                div()
                    .flex_none()
                    .px(s(16.))
                    .py(s(8.))
                    .border_t_1()
                    .border_color(look.border)
                    .text_size(s(12.))
                    .text_color(look.muted)
                    .child(counted),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_same_list_moves() {
        let ids: Vec<_> = (0..6).map(|_| NoteId::new()).collect();
        let list = |at: &[usize]| -> Rc<[NoteId]> { at.iter().map(|at| ids[*at]).collect() };
        let place = (Scope::All, NoteSort::UpdatedDesc, None);
        let mut moves = Moves::default();
        moves.follow(&place, &list(&[0, 1, 2, 3, 4]), true);
        assert!(moves.from.is_empty() && moves.new.is_empty());
        // the last one was edited, and a new one came after it
        assert!(moves.follow(&place, &list(&[4, 5, 0, 1, 2, 3]), true));
        // read again, it goes on
        assert!(!moves.follow(&place, &list(&[4, 5, 0, 1, 2, 3]), true));
        assert_eq!(moves.from.get(&ids[4]), Some(&3.));
        assert_eq!(moves.from.get(&ids[0]), Some(&-2.));
        assert!(moves.new.contains(&ids[5]) && moves.new.len() == 1);
        let other = (Scope::Untagged, NoteSort::UpdatedDesc, None);
        moves.follow(&other, &list(&[0, 1]), true);
        assert!(moves.from.is_empty() && moves.new.is_empty());
        moves.follow(&other, &list(&[1, 0]), false);
        assert!(moves.from.is_empty());
    }

    #[test]
    fn a_line_found_has_its_matches_marked() {
        let (line, marks) = found_line("the \u{2}beans\u{3}\nand \u{2}été\u{3}");
        assert_eq!(line, "the beans and été");
        let marked: Vec<_> = marks.into_iter().map(|mark| &line[mark]).collect();
        assert_eq!(marked, ["beans", "été"]);
    }
}
