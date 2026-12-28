// SPDX-License-Identifier: AGPL-3.0-or-later

//! The note in a window that is not on any screen: keys and mouse as the
//! system sends them. Every letter is 6 pixels wide there and a line 15 high.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use gpui::prelude::*;
use gpui::{
    Entity, FocusHandle, Modifiers, MouseButton, ScrollEvent, TestAppContext, VisualTestContext,
    div, hsla, point, size,
};

use super::*;
use crate::edit::Side;
use crate::rich::Wrap;

const LETTER: f32 = 6.;
const LINE: f32 = 15.;
/// The left of the words in a window as wide as those here.
const LEFT: f32 = 100.;
/// The note's own margin over its first row.
const TOP: f32 = 10.;

fn look() -> Look {
    let color = hsla(0., 0., 0.5, 1.);
    Look {
        font: "words".into(),
        code_font: "code".into(),
        ui_font: "buttons".into(),
        size: px(10.),
        leading: 1.5,
        even: true,
        measure: Measure {
            least: px(300.),
            most: px(600.),
            part: 0.75,
        },
        placeholder: "Start writing…".into(),
        text: color,
        muted: color,
        accent: color,
        on_accent: color,
        link: color,
        selection: color,
        code: color,
        block: color,
        border: color,
        line: color,
        page: color,
        found: color,
        callouts: Callouts {
            note: color,
            tip: color,
            important: color,
            warning: color,
            danger: color,
        },
        code_colors: CodeColors {
            keyword: color,
            text: color,
            number: color,
            comment: color,
            title: color,
            deletion: color,
        },
    }
}

/// A view of the app at an end of the note: it has the keyboard when it is
/// clicked, and counts what comes to it.
struct End {
    focus: FocusHandle,
    height: Pixels,
    clicks: usize,
    keys: String,
}

impl Render for End {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("end")
            .h(self.height)
            .w_full()
            .track_focus(&self.focus)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, _| this.clicks += 1),
            )
            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, _, _| {
                this.keys.push_str(&event.keystroke.key);
            }))
    }
}

type Told = Rc<RefCell<Vec<EditorEvent>>>;

struct Note<'a> {
    editor: Entity<Editor>,
    told: Told,
    cx: &'a mut VisualTestContext,
}

impl Note<'_> {
    fn source(&mut self) -> String {
        self.editor
            .read_with(self.cx, |editor, _| editor.source().to_owned())
    }

    fn selected(&mut self) -> String {
        self.editor
            .read_with(self.cx, |editor, _| editor.editing().selected_text())
    }

    fn caret(&mut self) -> (usize, usize) {
        let head = self
            .editor
            .read_with(self.cx, |editor, _| editor.editing().selection().head);
        (head.row, head.at)
    }

    fn select(&mut self, from: (usize, usize), to: (usize, usize)) {
        let place = |(row, at)| Place { row, at };
        self.run(|editor, cx| {
            editor.edit(cx, |editing| editing.select(place(from), place(to)));
        });
    }

    fn run<R>(&mut self, act: impl FnOnce(&mut Editor, &mut Context<Editor>) -> R) -> R {
        let out = self.editor.update(self.cx, act);
        self.cx.run_until_parked();
        out
    }

    /// What was told since the last time, less the changes.
    fn told(&mut self) -> Vec<EditorEvent> {
        self.cx.run_until_parked();
        let mut told = std::mem::take(&mut *self.told.borrow_mut());
        told.retain(|event| *event != EditorEvent::Changed);
        told
    }

    fn down(&mut self, at: Point<Pixels>, keys: Modifiers) {
        self.cx.simulate_mouse_move(at, None, keys);
        self.cx.simulate_mouse_down(at, MouseButton::Left, keys);
    }

    fn moved(&mut self, at: Point<Pixels>, keys: Modifiers) {
        self.cx.simulate_mouse_move(at, MouseButton::Left, keys);
    }

    fn up(&mut self, at: Point<Pixels>, keys: Modifiers) {
        self.cx.simulate_mouse_up(at, MouseButton::Left, keys);
    }

    fn click(&mut self, at: Point<Pixels>) {
        self.down(at, Modifiers::none());
        self.up(at, Modifiers::none());
    }

    fn drag(&mut self, from: Point<Pixels>, to: Point<Pixels>, keys: Modifiers) {
        self.down(from, Modifiers::none());
        let half = from + (to - from) / 2.;
        for at in [half, to] {
            self.moved(at, keys);
        }
        self.up(to, keys);
    }

    fn right(&mut self, at: Point<Pixels>) {
        self.cx.simulate_mouse_move(at, None, Modifiers::none());
        self.cx
            .simulate_mouse_down(at, MouseButton::Right, Modifiers::none());
        self.cx
            .simulate_mouse_up(at, MouseButton::Right, Modifiers::none());
    }

    fn menu(&mut self) -> MenuOn {
        match self.told().pop() {
            Some(EditorEvent::Menu { on, .. }) => on,
            other => panic!("no menu: {other:?}"),
        }
    }

    /// A view of the app, `height` high.
    fn end(&mut self, height: f32) -> Entity<End> {
        self.cx.update(|_, cx| {
            cx.new(|cx| End {
                focus: cx.focus_handle(),
                height: px(height),
                clicks: 0,
                keys: String::new(),
            })
        })
    }
}

/// The middle of the letter `at` of a line, in a note with nothing set in.
#[expect(clippy::cast_precision_loss, reason = "a few letters")]
fn letter(line: usize, at: usize) -> Point<Pixels> {
    point(
        px(LEFT + LETTER * (at as f32 + 0.4)),
        px(TOP + LINE * (line as f32 + 0.5)),
    )
}

/// `source` in a window 800 by 300.
fn open<'a>(source: &str, cx: &'a mut TestAppContext) -> Note<'a> {
    cx.update(bind_keys);
    let (editor, cx) = cx.add_window_view(|_, cx| Editor::new(source, look(), cx));
    cx.simulate_resize(size(px(800.), px(300.)));
    let told = Told::default();
    let kept = told.clone();
    cx.update(|window, cx| {
        cx.subscribe(&editor, move |_, event: &EditorEvent, _| {
            kept.borrow_mut().push(event.clone());
        })
        .detach();
        window.focus(&editor.focus_handle(cx), cx);
        window.activate_window();
    });
    cx.run_until_parked();
    Note { editor, told, cx }
}

fn lines(count: usize) -> String {
    let lines: Vec<_> = (0..count).map(|line| format!("line {line}")).collect();
    lines.join("\n\n")
}

#[test]
fn the_lines_are_a_part_of_the_room() {
    let measure = look().measure;
    let width = |room| f32::from(measure.width(px(room), px(20.)));
    for (room, wide) in [(700., 525.), (2000., 600.), (380., 300.), (320., 280.)] {
        assert!((width(room) - wide).abs() < 0.01, "{room}");
    }
}

#[test]
fn no_heading_is_smaller_than_the_words() {
    let editing = Editing::new("# a\n\n## a\n\n### a\n\n#### a\n\n##### a\n\n###### a");
    let sizes: Vec<_> = editing
        .document()
        .rows()
        .map(|row| layout::scale(row))
        .collect();
    assert_eq!(sizes.len(), 6);
    assert!(sizes.iter().all(|size| *size >= 1.), "{sizes:?}");
}

#[test]
fn a_key_that_is_none_binds_nothing() {
    for name in [
        "bold",
        "italic",
        "strike",
        "code",
        "link",
        "checklist",
        "deleteLine",
    ] {
        assert!(bound(name, "ctrl-shift-j").is_some(), "{name}");
    }
    assert!(bound("undo", "ctrl-j").is_none());
    for key in ["", " ", "ctrl-", "ctrl-a-b", "secondary-a"] {
        let _ = bound("bold", key);
    }
    assert!(bound("bold", "").is_none());
    assert!(bound("bold", "secondary-a").is_none());
}

#[gpui::test]
fn a_chosen_key_works_beside_the_first_one(cx: &mut TestAppContext) {
    let mut note = open("one", cx);
    note.cx
        .update(|_, cx| cx.bind_keys(bound("bold", "ctrl-j")));
    note.select((0, 0), (0, 3));
    note.cx.simulate_keystrokes("ctrl-j");
    assert_eq!(note.source(), "**one**");
}

// --- the head and the foot

#[gpui::test]
fn the_head_scrolls_with_the_note(cx: &mut TestAppContext) {
    let mut note = open(&lines(60), cx);
    let head = note.end(100.);
    note.run(|editor, cx| editor.set_head(Some(head.clone().into()), cx));
    // over it a press is its own
    note.click(point(px(LEFT + 5.), px(50.)));
    assert_eq!(head.read_with(note.cx, |head, _| head.clicks), 1);
    assert_eq!(note.caret(), (0, 0));
    // the first row is right under it
    note.click(point(px(LEFT + LETTER * 3.), px(100. + LINE / 2.)));
    assert_eq!(note.caret(), (0, 3));
    note.click(point(px(LEFT + LETTER * 3.), px(100. + LINE * 1.5)));
    assert_eq!(note.caret(), (1, 3));
    // the wheel over it moves the note
    note.cx.simulate_event(ScrollEvent {
        position: point(px(LEFT + 5.), px(50.)),
        delta: gpui::ScrollDelta::Pixels(point(px(0.), px(-60.))),
        ..ScrollEvent::default()
    });
    assert_eq!(note.run(|editor, _| editor.scroll_place()), (0, px(60.)));
    note.click(point(px(LEFT + LETTER * 2.), px(40. + LINE / 2.)));
    assert_eq!(note.caret(), (0, 2));
}

#[gpui::test]
fn a_field_out_of_sight_keeps_its_keys(cx: &mut TestAppContext) {
    let mut note = open(&lines(60), cx);
    let head = note.end(50.);
    note.run(|editor, cx| {
        editor.set_head(Some(head.clone().into()), cx);
    });
    note.cx.update(|window, cx| {
        let focus = head.read(cx).focus.clone();
        window.focus(&focus, cx);
    });
    note.run(|editor, cx| editor.go_to_place((30, px(0.)), cx));
    let source = note.source();
    // the note's own keys are not for it
    note.cx.simulate_keystrokes("a enter ctrl-b backspace");
    assert_eq!(
        head.read_with(note.cx, |head, _| head.keys.clone()),
        "aenterbbackspace"
    );
    assert_eq!(note.source(), source);
}

#[gpui::test]
fn up_to_the_first_line_shows_the_head(cx: &mut TestAppContext) {
    let mut note = open(&lines(60), cx);
    let head = note.end(100.);
    note.run(|editor, cx| editor.set_head(Some(head.into()), cx));
    note.select((40, 0), (40, 0));
    assert!(note.run(|editor, _| editor.scroll_place().0) > 0);
    note.cx.simulate_keystrokes("ctrl-home");
    assert_eq!(note.run(|editor, _| editor.scroll_place()), (0, px(0.)));
    note.run(|editor, cx| editor.go_to_place((1, px(0.)), cx));
    note.select((1, 0), (1, 0));
    note.cx.simulate_keystrokes("up");
    assert_eq!(note.run(|editor, _| editor.scroll_place()), (0, px(0.)));
}

#[gpui::test]
fn the_foot_is_under_the_last_row(cx: &mut TestAppContext) {
    for source in ["one", "one\n\n| a | b |\n| --- | --- |\n| c | d |"] {
        let mut note = open(source, cx);
        let foot = note.end(400.);
        note.run(|editor, cx| editor.set_foot(Some(foot.clone().into()), cx));
        note.click(point(px(LEFT + 5.), px(280.)));
        assert_eq!(foot.read_with(note.cx, |foot, _| foot.clicks), 1);
        // its end can be scrolled into sight, and the note comes back
        note.cx.simulate_event(ScrollEvent {
            position: point(px(LEFT + 5.), px(50.)),
            delta: gpui::ScrollDelta::Pixels(point(px(0.), px(-5000.))),
            ..ScrollEvent::default()
        });
        let place = note.run(|editor, _| editor.scroll_place());
        note.cx.update(|window, _| window.refresh());
        note.cx.run_until_parked();
        assert_eq!(note.run(|editor, _| editor.scroll_place()), place);
        assert!(place.1 > px(100.), "{place:?}");
        note.click(point(px(LEFT + 5.), px(140.)));
        assert_eq!(foot.read_with(note.cx, |foot, _| foot.clicks), 2);
        note.click(point(px(LEFT + 5.), px(200.)));
        assert_eq!(foot.read_with(note.cx, |foot, _| foot.clicks), 2);
    }
}

// --- places

#[gpui::test]
fn a_note_goes_back_to_where_it_was(cx: &mut TestAppContext) {
    let mut note = open(&lines(60), cx);
    note.run(|editor, cx| editor.go_to_place((20, px(7.)), cx));
    assert_eq!(note.run(|editor, _| editor.scroll_place()), (20, px(7.)));
    note.run(|editor, cx| editor.open("one\n\ntwo", cx));
    assert_eq!(note.run(|editor, _| editor.scroll_place()), (0, px(0.)));
    for place in [(20, px(7.)), (1, px(9000.)), (0, px(-5.))] {
        note.run(|editor, cx| editor.go_to_place(place, cx));
        assert_eq!(note.run(|editor, _| editor.scroll_place()), (0, px(0.)));
    }
}

// --- links

fn opened(url: &str, at_once: bool, position: Point<Pixels>) -> EditorEvent {
    EditorEvent::OpenLink {
        url: url.into(),
        at_once,
        position,
    }
}

#[gpui::test]
fn a_click_follows_a_link(cx: &mut TestAppContext) {
    let mut note = open("see [the shop](https://a.b) now", cx);
    let at = letter(0, 6);
    note.down(at, Modifiers::none());
    assert_eq!(note.told(), []);
    let near = at + point(px(2.), px(2.));
    note.moved(near, Modifiers::none());
    note.up(near, Modifiers::none());
    assert_eq!(note.told(), [opened("https://a.b", false, near)]);
    assert_eq!(note.selected(), "");
    note.down(at, Modifiers::control());
    note.up(at, Modifiers::control());
    assert_eq!(note.told(), [opened("https://a.b", true, at)]);
    note.click(letter(0, 1));
    assert_eq!(note.told(), []);
}

#[gpui::test]
fn selecting_over_a_link_does_not_follow_it(cx: &mut TestAppContext) {
    let mut note = open("see [the shop](https://a.b) now", cx);
    note.drag(letter(0, 5), letter(0, 8), Modifiers::none());
    assert_eq!(note.selected(), "he ");
    // out and back
    note.click(letter(0, 0));
    note.down(letter(0, 5), Modifiers::none());
    note.moved(letter(0, 9), Modifiers::none());
    note.moved(letter(0, 5), Modifiers::none());
    note.up(letter(0, 5), Modifiers::none());
    note.down(letter(0, 5), Modifiers::shift());
    note.up(letter(0, 5), Modifiers::shift());
    assert_eq!(note.told(), []);
}

#[gpui::test]
fn a_click_goes_to_a_note_or_a_heading(cx: &mut TestAppContext) {
    let source = format!(
        "[[Garden#Beds]] [up](#the-end) x\n\n{}\n\n# The end",
        lines(40)
    );
    let mut note = open(&source, cx);
    note.click(letter(0, 2));
    assert_eq!(
        note.told(),
        [EditorEvent::OpenNote("Garden".into(), "Beds".into())]
    );
    // the note's link is as wide as `Garden › Beds`
    note.click(letter(0, 15));
    assert_eq!(note.told(), []);
    assert!(note.run(|editor, _| editor.scroll_place().0) > 20);
}

#[gpui::test]
fn a_link_in_the_selection_is_followed_too(cx: &mut TestAppContext) {
    let mut note = open("see [the shop](u) now", cx);
    note.select((0, 0), (0, 12));
    note.click(letter(0, 6));
    assert_eq!(note.told(), [opened("u", false, letter(0, 6))]);
    assert_eq!(note.selected(), "");
    assert_eq!(note.caret().0, 0);
}

// --- the menu

#[gpui::test]
fn a_right_press_takes_the_word(cx: &mut TestAppContext) {
    let mut note = open("one two-three, four", cx);
    note.right(letter(0, 6));
    assert_eq!(note.selected(), "two-three");
    assert_eq!(note.menu(), MenuOn::default());
    // inside of what is selected nothing changes
    note.select((0, 0), (0, 7));
    note.right(letter(0, 2));
    assert_eq!(note.selected(), "one two");
    note.right(letter(0, 14));
    assert_eq!(note.selected(), "");
    // past the end of the line
    note.right(letter(0, 40));
    assert_eq!((note.selected(), note.caret()), (String::new(), (0, 19)));
}

#[gpui::test]
fn the_menu_knows_what_it_is_about(cx: &mut TestAppContext) {
    let mut note = open("a [link](u) [[Note]]\n\n- [x] done", cx);
    note.right(letter(0, 3));
    let on = note.menu();
    assert_eq!(on.link.as_deref(), Some("u"));
    note.run(Editor::follow);
    assert!(matches!(&note.told()[..], [EditorEvent::OpenLink { url, .. }] if url == "u"));
    note.right(letter(0, 9));
    assert_eq!(note.menu().note, Some(("Note".into(), String::new())));
    note.run(Editor::follow);
    assert_eq!(
        note.told(),
        [EditorEvent::OpenNote("Note".into(), String::new())]
    );
    note.right(letter(1, 6));
    assert_eq!(note.menu().task, Some(true));
    note.run(Editor::tick);
    assert_eq!(note.source(), "a [link](u) [[Note]]\n\n- [ ] done");
}

#[gpui::test]
fn the_menu_ticks_its_own_row_in_a_selection(cx: &mut TestAppContext) {
    let mut note = open("- [ ] one\n- [ ] two\n- [ ] six", cx);
    note.run(Editor::select_all);
    note.right(letter(1, 5));
    assert_eq!(note.menu().task, Some(false));
    note.run(Editor::tick);
    assert_eq!(note.source(), "- [ ] one\n- [x] two\n- [ ] six");
}

#[gpui::test]
fn a_key_opens_the_menu_at_the_caret(cx: &mut TestAppContext) {
    let mut note = open("one\n\n```js\nlet a\n```", cx);
    note.select((1, 2), (1, 2));
    for key in ["shift-f10", "menu"] {
        note.cx.simulate_keystrokes(key);
        let on = MenuOn {
            code: true,
            ..MenuOn::default()
        };
        assert_eq!(note.menu(), on);
    }
    note.run(Editor::ask_language_here);
    note.cx.simulate_keystrokes("down enter");
    assert_ne!(note.source(), "one\n\n```js\nlet a\n```");
}

#[gpui::test]
fn commands_with_nothing_to_do_change_nothing(cx: &mut TestAppContext) {
    let source = "one\n\ntwo";
    let mut note = open(source, cx);
    for raw in [false, true] {
        note.run(|editor, cx| {
            editor.set_raw(raw, cx);
            editor.follow(cx);
            editor.tick(cx);
            editor.ask_language_here(cx);
            editor.add_to_table(Side::Above, cx);
            editor.delete_row(cx);
            editor.delete_column(cx);
            editor.delete_table(cx);
            editor.set_wrap(Wrap::Left, cx);
            editor.cut(cx);
            editor.remove_target("a", cx);
            editor.set_link("", cx);
            editor.put_link("a", "", cx);
            assert!(!editor.has_selection());
        });
        assert_eq!(note.source(), source);
        assert_eq!(note.told(), []);
    }
    note.run(Editor::ask_link);
    assert_eq!(note.told(), []);
}

#[gpui::test]
fn asks_for_a_link_where_its_words_are(cx: &mut TestAppContext) {
    let mut note = open("see [it](u) now", cx);
    note.cx.simulate_keystrokes("ctrl-k");
    let around = |from: f32, wide: f32| {
        Bounds::new(
            point(px(LEFT + LETTER * from), px(TOP)),
            size(px(wide), px(LINE)),
        )
    };
    let asked = note.told();
    assert!(matches!(&asked[..],
        [EditorEvent::AskLink { url, text_too: true, .. }] if url.is_empty()));
    note.select((0, 5), (0, 5));
    note.cx.simulate_keystrokes("ctrl-k");
    let own = |url: &str, around| EditorEvent::AskLink {
        url: url.into(),
        text_too: false,
        around,
    };
    assert_eq!(note.told(), [own("u", around(4., LETTER * 2.))]);
    note.select((0, 0), (0, 3));
    note.cx.simulate_keystrokes("ctrl-k");
    assert_eq!(note.told(), [own("", around(0., LETTER * 3.))]);
}

// --- keys the note has no use for

#[gpui::test]
fn escape_goes_on_to_the_app(cx: &mut TestAppContext) {
    let note = open("one", cx);
    let heard = Rc::new(RefCell::new(Vec::new()));
    let kept = heard.clone();
    note.cx.update(|_, cx| {
        cx.observe_keystrokes(move |event, _, _| {
            // with an action, the note took it
            if event.action.is_none() {
                kept.borrow_mut().push(event.keystroke.key.clone());
            }
        })
        .detach();
    });
    note.cx.simulate_keystrokes("escape shift-tab left");
    assert_eq!(*heard.borrow(), ["escape", "tab"]);
}

#[gpui::test]
fn writing_starts_where_the_app_says(cx: &mut TestAppContext) {
    let mut note = open("# one\n\n- two", cx);
    let editor = note.editor.clone();
    note.cx
        .update(|window, cx| editor.update(cx, |editor, cx| editor.write_at_end(window, cx)));
    note.cx.simulate_input("x");
    assert_eq!(note.source(), "# one\n\n- two\n\nx");
    note.cx
        .update(|window, cx| editor.update(cx, |editor, cx| editor.focus_start(window, cx)));
    note.cx.simulate_input("y");
    assert_eq!(note.source(), "# yone\n\n- two\n\nx");
}

// --- carrying words

#[gpui::test]
fn words_selected_are_carried(cx: &mut TestAppContext) {
    let mut note = open("one **two** six\n\nend", cx);
    note.select((0, 4), (0, 7));
    note.drag(letter(0, 5), letter(1, 3), Modifiers::none());
    assert_eq!(note.source(), "one  six\n\nend**two**");
    assert_eq!(note.selected(), "two");
    note.cx.simulate_keystrokes("ctrl-z");
    assert_eq!(note.source(), "one **two** six\n\nend");
    note.select((0, 4), (0, 7));
    note.drag(letter(0, 5), letter(1, 0), Modifiers::control());
    assert_eq!(note.source(), "one **two** six\n\n**two**end");
}

#[gpui::test]
fn a_press_in_the_selection_can_be_a_click(cx: &mut TestAppContext) {
    let mut note = open("one two six", cx);
    note.select((0, 0), (0, 7));
    note.down(letter(0, 5), Modifiers::none());
    assert_eq!(note.selected(), "one two");
    let near = letter(0, 5) + point(px(3.), px(0.));
    note.moved(near, Modifiers::none());
    note.up(near, Modifiers::none());
    assert_eq!((note.selected(), note.caret()), (String::new(), (0, 5)));
    assert_eq!(note.source(), "one two six");
}

#[gpui::test]
fn words_let_go_in_the_selection_or_nowhere_stay(cx: &mut TestAppContext) {
    let mut note = open("one two six", cx);
    note.select((0, 0), (0, 7));
    note.drag(letter(0, 1), letter(0, 5), Modifiers::none());
    assert_eq!(note.selected(), "one two");
    note.drag(letter(0, 1), point(px(-20.), px(20.)), Modifiers::none());
    note.down(letter(0, 1), Modifiers::none());
    note.moved(letter(0, 10), Modifiers::none());
    note.cx.simulate_keystrokes("escape");
    note.up(letter(0, 10), Modifiers::none());
    assert_eq!(note.source(), "one two six");
    assert_eq!(note.selected(), "one two");
}

#[gpui::test]
fn cells_selected_are_not_carried(cx: &mut TestAppContext) {
    let table = "| aa | bb |\n| --- | --- |\n| cc | dd |\n\nend";
    let mut note = open(table, cx);
    note.select((0, 0), (3, 2));
    let bounds = note.run(|editor, _| editor.frame.as_ref().unwrap().row(0).unwrap().bounds);
    note.drag(bounds.center(), letter(5, 3), Modifiers::none());
    assert_eq!(note.source(), table);
}

// --- what comes from the app

#[gpui::test]
fn a_file_lands_on_the_words_or_at_their_end(cx: &mut TestAppContext) {
    let mut note = open("one two\n\nend", cx);
    let place = |note: &mut Note, at| note.run(|editor, _| editor.drop_place(at));
    assert_eq!(
        place(&mut note, letter(0, 3)),
        Some(Place { row: 0, at: 3 })
    );
    assert_eq!(
        place(&mut note, letter(9, 3)),
        Some(Place { row: 1, at: 3 })
    );
    assert_eq!(place(&mut note, point(px(50.), px(20.))), None);
    let to = place(&mut note, letter(0, 3));
    note.run(|editor, cx| {
        editor.show_drop(Some(letter(0, 3)), cx);
        editor.put(to, "![a](attachments/a.png)", true, cx);
        editor.show_drop(None, cx);
    });
    assert_eq!(note.source(), "one ![a](attachments/a.png) two\n\nend");
}

#[gpui::test]
fn a_file_goes_to_the_end_until_the_caret_is_placed(cx: &mut TestAppContext) {
    let mut note = open("one\n\ntwo", cx);
    note.run(|editor, cx| editor.put_on_own_line("[a](b)", cx));
    assert_eq!(note.source(), "one\n\ntwo\n\n[a](b)");
    note.run(|editor, cx| editor.open("one\n\ntwo", cx));
    note.click(letter(0, 1));
    note.run(|editor, cx| editor.put_on_own_line("[a](b)", cx));
    assert_eq!(note.source(), "one\n\n[a](b)\n\ntwo");
}

struct Board(Rc<RefCell<[String; 3]>>);

impl Clipboard for Board {
    fn write(&self, text: &str, html: &str, markdown: &str, _: &mut App) {
        *self.0.borrow_mut() = [text, html, markdown].map(str::to_owned);
    }
}

#[gpui::test]
fn copies_to_the_app_in_three_ways(cx: &mut TestAppContext) {
    let mut note = open("one **two**", cx);
    let held = Rc::new(RefCell::default());
    let board = Rc::new(Board(held.clone()));
    note.run(|editor, _| editor.set_clipboard(board));
    note.run(Editor::select_all);
    note.cx.simulate_keystrokes("ctrl-c");
    let all = ["one two", "one <strong>two</strong>", "one **two**"].map(str::to_owned);
    assert_eq!(*held.borrow(), all);
    note.cx.simulate_keystrokes("ctrl-x");
    assert_eq!(*held.borrow(), all);
    assert_eq!(note.source(), "");
    note.run(|editor, cx| editor.paste_markdown("one **two**", cx));
    assert_eq!(note.source(), "one **two**");
    note.run(|editor, cx| {
        editor.set_raw(true, cx);
        editor.select_all(cx);
        editor.copy(cx);
    });
    assert_eq!(
        *held.borrow(),
        ["one **two**", "", "one **two**"].map(str::to_owned)
    );
}

#[gpui::test]
fn what_typing_turns_into_stays_with_the_next_note(cx: &mut TestAppContext) {
    let mut note = open("", cx);
    note.run(|editor, cx| {
        let typing = Typing {
            lists: false,
            arrow: None,
            emoji: false,
        };
        editor.set_typing(typing, cx);
        editor.open("", cx);
    });
    note.cx.simulate_input("- a -> :tada:");
    assert_eq!(
        note.run(|editor, _| editor.editing().document().row(0).rich.text().to_owned()),
        "- a -> :tada:"
    );
}

// --- misspelled words

/// Knows one word that is wrong, and counts the texts it is asked about.
struct Speller(Rc<RefCell<Vec<String>>>);

impl Spelling for Speller {
    fn check(&self, texts: Vec<String>, _: &mut App) -> Task<Vec<Vec<Range<usize>>>> {
        let found = texts
            .iter()
            .map(|text| {
                text.match_indices("wrng")
                    .map(|(at, own)| at..at + own.len())
                    .collect()
            })
            .collect();
        self.0.borrow_mut().extend(texts);
        Task::ready(found)
    }
}

fn spelled<'a>(source: &str, cx: &'a mut TestAppContext) -> (Note<'a>, Rc<RefCell<Vec<String>>>) {
    let asked = Rc::new(RefCell::new(Vec::new()));
    let mut note = open(source, cx);
    let by = Rc::new(Speller(asked.clone()));
    note.run(|editor, cx| editor.set_spelling(Some(by), cx));
    settle(&mut note);
    (note, asked)
}

fn settle(note: &mut Note) {
    note.cx.update(|window, _| window.refresh());
    note.cx.run_until_parked();
    note.cx.executor().advance_clock(Duration::from_millis(300));
    note.cx.run_until_parked();
}

fn wrong_at(note: &mut Note, row: usize, at: usize) -> Option<String> {
    note.run(|editor, _| Some(editor.misspelled_at(Place { row, at })?.1))
}

#[gpui::test]
fn a_misspelled_word_is_known_and_corrected(cx: &mut TestAppContext) {
    let (mut note, asked) = spelled("a **wrng** word\n\n`wrng` [[wrng]]\n\n```\nwrng\n```", cx);
    assert_eq!(wrong_at(&mut note, 0, 3), Some("wrng".into()));
    assert_eq!(wrong_at(&mut note, 0, 8), None);
    // code and links to notes are no words of a language
    assert_eq!(wrong_at(&mut note, 1, 2), None);
    assert_eq!(wrong_at(&mut note, 2, 2), None);
    assert!(!asked.borrow().iter().any(|text| text == "wrng"));
    note.right(letter(0, 3));
    assert_eq!(note.menu().misspelled.as_deref(), Some("wrng"));
    note.run(|editor, cx| editor.correct("wrong", cx));
    assert!(note.source().starts_with("a **wrong** word"));
    note.run(|editor, cx| editor.edit(cx, |e| assert!(e.undo())));
    assert!(note.source().starts_with("a **wrng** word"));
}

#[gpui::test]
fn the_other_marks_of_a_row_stay_while_it_is_edited(cx: &mut TestAppContext) {
    let (mut note, _) = spelled("wrng é one wrng", cx);
    note.select((0, 11), (0, 11));
    note.cx.simulate_input("s");
    note.cx.run_until_parked();
    assert_eq!(wrong_at(&mut note, 0, 2), Some("wrng".into()));
    assert_eq!(wrong_at(&mut note, 0, 15), Some("wrng".into()));
}

#[gpui::test]
fn a_word_being_typed_is_left_alone_until_it_is_done(cx: &mut TestAppContext) {
    let (mut note, asked) = spelled("one", cx);
    note.select((0, 3), (0, 3));
    note.cx.simulate_input(" wrng");
    settle(&mut note);
    assert_eq!(wrong_at(&mut note, 0, 5), None);
    note.cx.simulate_input(" ");
    settle(&mut note);
    assert_eq!(wrong_at(&mut note, 0, 5), Some("wrng".into()));
    // the same words are asked about once
    let before = asked.borrow().len();
    settle(&mut note);
    note.cx.simulate_keystrokes("left left home");
    settle(&mut note);
    assert_eq!(asked.borrow().len(), before);
}
