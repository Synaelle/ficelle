// SPDX-License-Identifier: AGPL-3.0-or-later

//! From an export to the notes: what is settled, what is shown first, what
//! is written, and what a second import leaves.

use std::sync::atomic::{AtomicBool, Ordering};

use app_core::model::{Note as Written, NoteScope, NoteSort};
use app_core::store::{ImportBatch, ImportPlace};
use app_protocol::files::FilesPolicy;

use super::*;
use crate::dates::Moment;
use crate::model::{Content, File, Folder, Model, Report, WarningKind, file_ref, note_ref};
use crate::settle::{file_address, settle, snippet};
use crate::{Counts, IMPORTERS, Importer, Preview, count_warnings, importer_for};

const TAGS: &str = "Tags: {tags}";

fn importer(id: &str) -> &'static Importer {
    IMPORTERS.iter().find(|importer| importer.id == id).unwrap()
}

/// What an export would bring in, read as Markdown.
fn preview(export: Export, notes: &Vaulted) -> Preview {
    Preview::read(export, importer("markdown"), TAGS, notes, &mut |_, _| {}).unwrap()
}

/// Writes all of it into a folder named `name`.
fn write(preview: &mut Preview, name: &str, notes: &Vaulted) -> crate::Written {
    let stop = AtomicBool::new(false);
    preview
        .write(name, None, notes, &mut |_, _| {}, &stop)
        .unwrap()
}

/// Every note there, by title.
fn all(notes: &Vaulted) -> Vec<Written> {
    let all = notes.with(|store, _| {
        let list = store.list_notes(NoteScope::All, NoteSort::TitleAsc)?;
        list.iter().map(|note| store.note(note.id)).collect()
    });
    all.unwrap()
}

#[test]
fn an_export_is_told_from_the_others() {
    let markdown = export("x", &[("a.md", b"a")]);
    assert_eq!(detect(&markdown), Some(importer("markdown")));
    assert_eq!(detect(&export("x", &[("a.png", b"")])), None);
    // one picked for it reads it when it is sure at all
    let picked = |id| importer_for(&markdown, importer(id)).map(|importer| importer.id);
    assert_eq!(picked("joplin"), Some("markdown"));
    let ids = [("a.json", "roam"), ("Journal.json", "day-one")];
    for (path, id) in ids {
        let json = export("x", &[(path, b"[]")]);
        assert_eq!(detect(&json).unwrap().id, id);
        assert_eq!(
            importer_for(&json, importer("day-one")).unwrap().id,
            "day-one"
        );
    }
}

#[test]
fn titles_links_files_tags_and_folders_are_settled() {
    let folder = |key: &str, parent: Option<&str>| Folder {
        key: key.into(),
        parent: parent.map(Into::into),
        name: key.into(),
    };
    let own = |key: &str, title: &str, body: String| Note {
        key: key.into(),
        title: title.into(),
        body,
        ..Note::default()
    };
    let picture = |name: &str, entry: &str| File {
        name: name.into(),
        mime: "image/png".into(),
        content: Content::Entry(entry.into()),
    };
    let first = Note {
        tags: ["#x", "X", " y "].map(str::to_owned).to_vec(),
        ..own(
            "a",
            "Plan",
            format!("see [[{}#Goals|the other]]", note_ref("b", "Plan")),
        )
    };
    let second = Note {
        files: vec![
            picture("a (1).png", "img/a (1).png"),
            picture("gone.png", "missing.png"),
        ],
        ..own(
            "b",
            " plan ",
            format!(
                "[[{}]] [[{}]] ![p]({}) {}",
                note_ref("nowhere", "Lost note"),
                note_ref("c", "C"),
                file_ref("a (1).png"),
                file_ref("ghost.png")
            ),
        )
    };
    let model = Model {
        folders: vec![
            folder("child", Some("top")),
            folder("top", None),
            folder("orphan", Some("gone")),
            folder("one", Some("two")),
            folder("two", Some("one")),
        ],
        notes: vec![first, second, own("c", "C# notes", String::new())],
    };
    let mut progress = |_, _| {};
    let mut report = Report::new(&mut progress);
    let settled = settle(model, &|path| path == "img/a (1).png", &mut report);
    let [first, second, _] = &settled.notes[..] else {
        panic!("three notes")
    };
    assert_eq!(second.title, "plan 2");
    assert_eq!(first.body, "see [[plan 2#Goals|the other]]");
    assert_eq!(first.tags, ["x", "y"]);
    assert_eq!(
        second.body,
        "[[Lost note]] C# notes ![p](attachments/a%20%281%29.png) attachments/ghost.png"
    );
    assert_eq!(file_address("a (1).png"), "attachments/a%20%281%29.png");
    assert_eq!(files(second), ["a (1).png"]);
    let folders = settled.folders.iter();
    let folders: Vec<_> = folders
        .map(|f| (f.key.as_str(), f.parent.as_deref()))
        .collect();
    assert_eq!(
        folders,
        [
            ("top", None),
            ("orphan", None),
            ("child", Some("top")),
            // a loop of them ends at the top
            ("one", None),
            ("two", None),
        ]
    );
    assert_eq!(
        count_warnings(&report.warnings),
        [
            (WarningKind::LinkMissing, 1),
            (WarningKind::FileMissing, 2),
            (WarningKind::Simplified, 1),
        ]
    );
}

#[test]
fn the_start_of_a_note_reads_as_text() {
    let text = "# Title\n\n![pic](attachments/a.png){width=3} See [[Seeds#Spring|seeds]], \
        [web](https://e.org) **bold** `code`\n- [x] done";
    assert_eq!(snippet(text, 160), "Title See seeds, web bold code done");
    assert_eq!(snippet(text, 9), "Title See…");
    let table = "| Name | Status |\n| --- | :-: |\n| Ship | Done |";
    assert_eq!(snippet(table, 160), "Name Status Ship Done");
}

const VAULT: [(&str, &[u8]); 8] = [
    (
        "Notes/Plan.md",
        b"---\ntags: [work]\ncreated: 2024-03-01T09:00:00Z\n---\n# Big plan\nSee [[Ideas]], [[Ideas#Later|later]] and [the log](../Log%20book.md).\n![[diagram.png|300]] and ![photo](attachments/photo one.jpg)\n\n```\n[[not a link]]\n```\n#urgent",
    ),
    (
        "Notes/Ideas.md",
        b"Just ideas. [[Nowhere]] ![[lost.png]] [a](report (final).pdf)",
    ),
    ("Notes/report (final).pdf", &[9]),
    ("Log book.md", b"Entries [web](https://example.com)"),
    ("Notes/attachments/photo one.jpg", &[1, 2, 3]),
    ("assets/diagram.png", &[4, 5]),
    (".obsidian/app.json", b"{}"),
    (".trash/Old.md", b"old"),
];

#[test]
fn a_folder_is_shown_and_written_with_its_links_files_tags_and_dates() {
    let notes = Vaulted::new();
    let mut shown = preview(export("Vault", &VAULT), &notes);
    let created = Moment::of(&[2024, 3, 1, 9]).utc().unwrap();
    let counts = Counts {
        notes: 3,
        folders: 1,
        files: 3,
        tags: 1,
        skipped: 0,
    };
    assert_eq!(shown.counts, counts);
    assert_eq!(shown.dates, Some((created, CHANGED)));
    assert_eq!(shown.folders, ["Notes"]);
    assert_eq!(shown.first[0].title, "Big plan");
    assert_eq!(shown.first[1].start, "Just ideas. Nowhere !lost.png a");
    assert_eq!(
        told(&shown.warnings),
        ["fileMissing lost.png", "linkMissing Nowhere"]
    );
    let mut steps = Vec::new();
    let written = shown
        .write(
            "Markdown, today",
            None,
            &notes,
            &mut |done, total| steps.push((done, total)),
            &AtomicBool::new(false),
        )
        .unwrap();
    assert_eq!(steps, [(3, 3)]);
    assert_eq!(
        (written.notes, written.skipped, written.stopped),
        (3, 0, false)
    );

    let all = all(&notes);
    let [plan, ideas, log] = &all[..] else {
        panic!("three notes")
    };
    assert_eq!(log.folder_id, written.folder);
    assert_ne!(plan.folder_id, written.folder);
    assert_eq!(plan.folder_id, ideas.folder_id);
    // in the folder it came in, its tag over the text
    assert_eq!(plan.tags, ["Markdown, today/Notes"]);
    assert_eq!(
        plan.body,
        "Tags: work\n\nSee [[Ideas]], [[Ideas#Later|later]] and [[Log book|the log]].\n![diagram](attachments/diagram.png){width=300} and ![photo](attachments/photo%20one.jpg)\n\n```\n[[not a link]]\n```\n#urgent"
    );
    assert!(
        ideas
            .body
            .contains("[a](attachments/report%20%28final%29.pdf)")
    );
    assert_eq!(plan.created_at, created);
    let files = notes
        .with(|store, _| store.list_attachments(plan.id))
        .unwrap();
    let mut files: Vec<_> = files.into_iter().map(|file| file.file_name).collect();
    files.sort_unstable();
    assert_eq!(files, ["diagram.png", "photo one.jpg"]);

    // the same export again has nothing new
    let again = preview(export("Vault", &VAULT), &notes);
    assert_eq!((again.counts.notes, again.counts.skipped), (0, 3));
    // another with notes at the same paths does
    let other: [(&str, &[u8]); 2] = [("Notes/Plan.md", b"Another plan"), ("Notes/Ideas.md", b"")];
    let other = preview(export("Other", &other), &notes);
    assert_eq!((other.counts.notes, other.counts.skipped), (2, 0));
}

#[test]
fn a_note_is_in_one_folder_and_its_other_tags_are_over_its_text() {
    let notes = Vaulted::new();
    let files: [(&str, &[u8]); 3] = [
        (
            "Work/Plan.md",
            b"---\ntags: [Work, urgent_now, home]\n---\nCall the mason. #home",
        ),
        (
            "Beds.md",
            b"---\ntags: [Work/Garden, seeds]\n---\nThree beds.",
        ),
        ("Loose.md", b"No tag."),
    ];
    let mut shown = preview(export("Notes", &files), &notes);
    let counts = shown.counts;
    assert_eq!((counts.notes, counts.folders, counts.tags), (3, 2, 2));
    write(&mut shown, "In", &notes);
    let all = all(&notes);
    let read: Vec<_> = all
        .iter()
        .map(|n| (n.title.as_str(), n.tags[0].as_str(), n.body.as_str()))
        .collect();
    assert_eq!(
        read,
        [
            // the folder its tag names is made inside the one there
            ("Beds", "In/Work/Garden", "Tags: seeds\n\nThree beds."),
            ("Loose", "In", "No tag."),
            // the name of its folder and a tag in the text are not said again
            (
                "Plan",
                "In/Work",
                "Tags: urgent\\_now\n\nCall the mason. #home"
            ),
        ]
    );
    let again = preview(export("Notes", &files), &notes);
    assert_eq!((again.counts.notes, again.counts.skipped), (0, 3));
}

#[test]
fn front_matter_that_is_not_read_is_told() {
    let text = b"---\ntitle: Plan\ndescription: Keep this sentence\nsummary: |\n  Two lines\n  of text\n---\nBody";
    let read = read(export("Notes", &[("Plan.md", text)]), "markdown");
    assert_eq!(read.model.notes[0].body, "Body");
    assert!(
        read.warnings
            .iter()
            .all(|w| w.note.as_deref() == Some("Plan"))
    );
    assert_eq!(
        told(&read.warnings),
        [
            "dropped description: Keep this sentence",
            "dropped summary: | Two lines of text",
        ]
    );
}

#[test]
fn letters_the_marks_are_made_of_stay_apart_from_them() {
    let text = "Icons \u{e000}home\u{e001}x\u{e002} and \u{e003}file\u{e004} here";
    let read = read(
        export("Icons", &[("Icons.md", text.as_bytes())]),
        "markdown",
    );
    assert_eq!(
        read.model.notes[0].body,
        "Icons &#xE000;home&#xE001;x&#xE002; and &#xE003;file&#xE004; here"
    );
    assert!(read.warnings.is_empty());
}

#[test]
fn notes_are_known_by_what_the_app_before_knew_them_by() {
    // made with the web version of the importers
    let keys = [
        "Notes/Ideas.md\nd86dfd8aa577306d",
        "Notes/Plan.md\n79cef97c2293cc3a",
    ];
    let read = read(export("Vault", &VAULT[..6]), "markdown");
    for key in keys {
        assert!(read.model.notes.iter().any(|note| note.key == key), "{key}");
    }

    // and by their path alone in an older one
    let notes = Vaulted::new();
    let files: [(&str, &[u8]); 2] = [("a.md", b"one"), ("b.md", b"two")];
    let older = |key: &str| app_core::store::ImportNote {
        key: key.into(),
        ..Default::default()
    };
    let batch = ImportBatch {
        importer: "markdown".into(),
        notes: vec![older("a.md"), older("b.md")],
        ..ImportBatch::default()
    };
    let done = notes.with(|store, _| {
        let mut place = ImportPlace::new(store.begin_import("Old")?);
        store.import_batch(&mut place, &batch)
    });
    assert_eq!(done.unwrap().len(), 2);
    let again = preview(export("Old", &files), &notes);
    assert_eq!((again.counts.notes, again.counts.skipped), (0, 2));
}

#[test]
fn a_page_is_known_though_another_version_made_other_markdown_of_it() {
    let notes = Vaulted::new();
    let page = |title: &str, text: &str| format!("<title>{title}</title><p>{text}</p>");
    let older = |title: &str, body: &str, created| app_core::store::ImportNote {
        key: format!("{title}.html\n0123456789abcdef"),
        title: title.into(),
        body: body.into(),
        created: Some(created),
        ..Default::default()
    };
    let batch = ImportBatch {
        importer: "html".into(),
        notes: vec![
            older("words", "Tags: a\n\n2 \\* 3 \\[beds\\]", 5),
            older("time", "Since edited", CHANGED),
            older("other", "Another page", 5),
        ],
        ..ImportBatch::default()
    };
    let done = notes.with(|store, _| {
        let mut place = ImportPlace::new(store.begin_import("Old")?);
        store.import_batch(&mut place, &batch)
    });
    assert_eq!(done.unwrap().len(), 3);
    let files = [
        ("words.html", page("words", "2 * 3 [beds]")),
        ("time.html", page("time", "three beds")),
        ("other.html", page("other", "three beds")),
    ];
    let files: Vec<(&str, &[u8])> = files
        .iter()
        .map(|(path, text)| (*path, text.as_bytes()))
        .collect();
    let shown = Preview::read(
        export("site", &files),
        importer("html"),
        TAGS,
        &notes,
        &mut |_, _| {},
    )
    .unwrap();
    assert_eq!((shown.counts.notes, shown.counts.skipped), (1, 2));
}

/// 250 notes.
fn many() -> Export {
    let names: Vec<_> = (0..250)
        .map(|i| (format!("n{i}.md"), format!("note {i}")))
        .collect();
    let files: Vec<(&str, &[u8])> = names
        .iter()
        .map(|(name, text)| (name.as_str(), text.as_bytes()))
        .collect();
    export("Many", &files)
}

#[test]
fn an_import_stopped_between_batches_goes_on_the_next_time() {
    let notes = Vaulted::new();
    let mut shown = preview(many(), &notes);
    let stop = AtomicBool::new(false);
    let mut halt = |done, _| stop.store(done >= 100, Ordering::Relaxed);
    let written = shown.write("Many", None, &notes, &mut halt, &stop).unwrap();
    assert_eq!((written.notes, written.stopped), (100, true));
    assert!(written.folder.is_some());
    let rest = preview(many(), &notes);
    assert_eq!((rest.counts.notes, rest.counts.skipped), (150, 100));

    // stopped at once, it leaves no folder
    let folders = || notes.with(|store, _| store.list_folders()).unwrap().len();
    let before = folders();
    let written = shown
        .write("Many", None, &notes, &mut |_, _| {}, &stop)
        .unwrap();
    assert_eq!((written.notes, written.folder), (0, None));
    assert_eq!(folders(), before);
}

#[test]
fn an_export_of_this_app_comes_back_with_its_empty_folders() {
    let front = |title: &str, pinned: bool| {
        format!(
            "---\nid: 01J0000000000000000000000{}\ntitle: \"{title}\"\ntags: [\"garden\"]\npinned: {pinned}\n\
             created: 2024-03-01T09:00:00Z\nupdated: 2025-06-01T10:00:00Z\n---\n\n",
            if pinned { 'A' } else { 'B' }
        )
    };
    let plan = front("Tomato trellis plan", true) + "![vines](attachments/vines.png)\n";
    let inbox = front("Inbox", false) + "Buy twine.\n";
    let files: [(&str, &[u8]); 9] = [
        ("Projects/Garden/Tomato trellis plan.md", plan.as_bytes()),
        ("Projects/Garden/attachments/vines.png", &[1, 2, 3]),
        ("Projects/Garden/attachments/Notes about it.md", b"a file"),
        ("Inbox.md", inbox.as_bytes()),
        ("attachments 2/Inside.md", b"# Inside"),
        ("Work/", b""),
        ("Work/Empty/", b""),
        ("attachments/", b""),
        // where pictures are kept, which was no folder of notes
        ("pictures/unused.png", &[4]),
    ];
    let notes = Vaulted::new();
    let mut shown = preview(zipped(&files), &notes);
    // Projects, Garden in it, attachments 2, Work, Empty in it, and the
    // folder that Inbox names itself
    let counts = shown.counts;
    assert_eq!((counts.notes, counts.folders, counts.files), (3, 6, 1));
    assert_eq!(
        told(&shown.warnings),
        [
            "fileLeftOut Projects/Garden/attachments/Notes about it.md",
            "fileLeftOut pictures/unused.png",
        ]
    );
    write(&mut shown, "Back", &notes);
    let all_notes = all(&notes);
    let plan = all_notes
        .iter()
        .find(|n| n.title == "Tomato trellis plan")
        .unwrap();
    assert!(plan.pinned);
    assert_eq!(Some(plan.created_at), Moment::of(&[2024, 3, 1, 9]).utc());
    assert_eq!(plan.body, "Tags: garden\n\n![vines](attachments/vines.png)");
    let tags = notes.with(|store, _| store.list_tags()).unwrap();
    let names: Vec<_> = tags.iter().map(|tag| tag.name.as_str()).collect();
    for name in [
        "Back/Work",
        "Back/Work/Empty",
        "Back/attachments 2",
        "Back/garden",
    ] {
        assert!(names.contains(&name), "{name} in {names:?}");
    }

    // one more note later does not bring the empty folders again
    let mut more = files.to_vec();
    more.push(("Later.md", b"later"));
    let again = preview(zipped(&more), &notes);
    assert_eq!((again.counts.notes, again.counts.folders), (1, 0));
}

#[test]
fn files_the_server_refuses_are_left_out_and_said() {
    let policy = FilesPolicy {
        max_file_bytes: 2,
        quota_bytes: 0,
        allowed_types: Vec::new(),
        blocked_types: vec![".pdf".into()],
        max_files_per_note: 0,
        image_max_px: 0,
        image_quality: 80,
        thumbnails: false,
        retention_days: 30,
    };
    let notes = Vaulted::new();
    let mut shown = preview(export("Vault", &VAULT), &notes);
    let stop = AtomicBool::new(false);
    let written = shown
        .write("In", Some(&policy), &notes, &mut |_, _| {}, &stop)
        .unwrap();
    let left = written
        .warnings
        .iter()
        .filter_map(|w| Some((w.detail.as_str(), w.why?)));
    assert_eq!(
        left.collect::<Vec<_>>(),
        [
            ("photo one.jpg", "tooLarge"),
            ("report (final).pdf", "typeRefused")
        ]
    );
}

#[test]
fn an_import_can_run_off_the_window_s_thread() {
    let mut shown = preview(many(), &Vaulted::new());
    let notes = Vaulted::new();
    let written = std::thread::scope(|scope| {
        let work = scope.spawn(|| write(&mut shown, "Many", &notes));
        work.join().unwrap()
    });
    assert_eq!(written.notes, 250);
}

#[test]
fn a_folder_on_the_disk_is_read_as_its_archive_is() {
    let dir = tempfile::tempdir().unwrap();
    for (path, bytes) in VAULT {
        let path = dir.path().join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, bytes).unwrap();
    }
    std::fs::create_dir(dir.path().join("Later")).unwrap();
    let notes = Vaulted::new();
    let shown = preview(Export::open(dir.path()).unwrap(), &notes);
    assert_eq!(shown.folders, ["Later", "Notes"]);
    assert_eq!(shown.counts.files, 3);
}
