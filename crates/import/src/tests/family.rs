// SPDX-License-Identifier: AGPL-3.0-or-later

//! The apps that keep Markdown, and those whose export is one JSON file.

use serde_json::json;

use super::*;
use crate::dates::Moment;

fn local(numbers: &[i64]) -> Option<i64> {
    Moment::of(numbers).local()
}

fn utc(numbers: &[i64]) -> Option<i64> {
    Moment::of(numbers).utc()
}

#[test]
fn obsidian_with_its_tags_and_without_its_settings_and_trash() {
    let read = read(
        export(
            "Vault",
            &[
                (".obsidian/app.json", b"{\"attachmentFolderPath\":\"files\"}"),
                (".trash/Old.md", b"gone"),
                (
                    "Daily/2025-01-15.md",
                    b"---\ncreated: 2025-01-15\naliases: [today]\n---\nMet #people/anna about [[Project X|X]] ![[shot.png]]",
                ),
                (
                    "Project X.md",
                    b"# Project X\n%%private%% and ==highlight== > [!note] callout\n#work",
                ),
                ("Recettes.md", b"# Desserts\nTarte"),
                ("files/shot.png", &[1]),
            ],
        ),
        "obsidian",
    );
    assert_eq!(titles(&read), ["2025-01-15", "Project X", "Recettes"]);
    // a note is called as its file is, the heading stays in it
    assert_eq!(note(&read, "Recettes").body, "# Desserts\nTarte");
    let aliases = &read.warnings[0];
    assert_eq!(aliases.kind.key(), "dropped");
    assert_eq!(aliases.note.as_deref(), Some("2025-01-15"));
    assert_eq!(aliases.detail, "aliases: today");
    let daily = note(&read, "2025-01-15");
    assert_eq!(daily.tags, ["people/anna"]);
    assert_eq!(daily.created, local(&[2025, 1, 15]));
    assert_eq!(
        daily.body,
        "Met #people/anna about [[Project X|X]] ![shot](attachments/shot.png)"
    );
    assert_eq!(note(&read, "Project X").tags, ["work"]);
    assert_eq!(folder_names(&read), ["Daily"]);
}

#[test]
fn zettlr_finds_notes_by_their_id_and_dates_them_by_it() {
    let read = read(
        export(
            "Zettelkasten",
            &[
                (".ztr-directory", b"{}"),
                (
                    "20250115103000 Atomic notes.md",
                    b"---\ntitle: Atomic notes\nkeywords: [method]\n---\nSee [[20250116090000]].",
                ),
                ("20250116090000 Links.md", b"Links matter #idea"),
            ],
        ),
        "zettlr",
    );
    let atomic = note(&read, "Atomic notes");
    assert_eq!(atomic.tags, ["method"]);
    assert_eq!(atomic.body, "See [[20250116090000 Links]].");
    assert_eq!(atomic.created, local(&[2025, 1, 15, 10, 30]));
    assert_eq!(note(&read, "20250116090000 Links").tags, ["idea"]);
}

#[test]
fn logseq_with_its_properties_tasks_tags_and_blocks() {
    let read = read(
        export(
            "graph",
            &[
                ("logseq/config.edn", b"{}"),
                ("logseq/bak/pages/x.md", b"backup"),
                (
                    "pages/Projects___Garden.md",
                    b"title:: Projects/Garden\ntags:: outdoor, [[home life]]\n\n- TODO dig the bed\n- DONE buy seeds\n  id:: 6512bd43-d9ca-4e4e-b2e1-6f7a5c3a9b01\n- See [[Oct 27th, 2025]] and #[[two words]]\n- {{query (todo now)}}\n- ![bed](../assets/bed.png)",
                ),
                (
                    "journals/2025_10_27.md",
                    b"- Planted things ((6512bd43-d9ca-4e4e-b2e1-6f7a5c3a9b01))\n- lost ((00000000-0000-0000-0000-000000000000))\n- {{embed [[Projects/Garden]]}}",
                ),
                ("assets/bed.png", &[7]),
                ("pages/notes.org", b"* org"),
            ],
        ),
        "logseq",
    );
    let garden = note(&read, "Projects/Garden");
    assert_eq!(garden.tags, ["outdoor", "home life", "two words"]);
    assert_eq!(
        garden.body,
        "- [ ] dig the bed\n- [x] buy seeds\n- See [[2025-10-27]] and [[two words]]\n\n- ![bed](attachments/bed.png)"
    );
    let day = note(&read, "2025-10-27");
    assert_eq!(day.folder.as_deref(), Some("journals"));
    assert_eq!(day.created, local(&[2025, 10, 27]));
    assert!(day.body.contains("Planted things buy seeds"));
    assert!(day.body.contains("[[Projects/Garden]]"));
    assert_eq!(
        told(&read.warnings),
        [
            "dropped {{query (todo now)}}",
            "linkMissing ((00000000-0000-0000-0000-000000000000))",
            "linkMissing two words",
            "unreadable pages/notes.org",
        ]
    );
}

#[test]
fn bear_bundles_with_their_info_files_and_tags() {
    let recipes = json!({ "net.shinyfrog.bear": {
        "creationDate": 700_000_000,
        "modificationDate": "2024-05-01T10:00:00Z",
        "uniqueIdentifier": "BEAR-1",
        "pinned": 1,
    }});
    let shopping = json!({ "net.shinyfrog.bear": {
        "creationDate": 700_000_000,
        "uniqueIdentifier": "BEAR-2",
        "archived": 1,
        "trashed": 1,
    }});
    let read = read(
        export(
            "Bear Notes.bear2bk",
            &[
                (
                    "Recipes.textbundle/text.markdown",
                    b"# Recipes\nBread ~underlined~ #food/baking #two words# and [[Shopping]]\n![](assets/bread.jpg)<!-- {\"width\":200} -->",
                ),
                ("Recipes.textbundle/info.json", recipes.to_string().as_bytes()),
                ("Recipes.textbundle/assets/bread.jpg", &[1, 2]),
                ("Shopping.textbundle/text.markdown", b"# Shopping\nmilk"),
                ("Shopping.textbundle/info.json", shopping.to_string().as_bytes()),
            ],
        ),
        "bear",
    );
    let recipes = note(&read, "Recipes");
    assert_eq!(recipes.key, "BEAR-1");
    assert!(recipes.pinned);
    assert_eq!(recipes.created, Some((700_000_000 + 978_307_200) * 1000));
    assert_eq!(recipes.updated, utc(&[2024, 5, 1, 10]));
    assert_eq!(recipes.tags, ["food/baking", "two words"]);
    assert_eq!(
        recipes.body,
        "Bread underlined #food/baking #two words# and [[Shopping]]\n![](attachments/bread.jpg)"
    );
    let shopping = note(&read, "Shopping");
    assert!(shopping.trashed);
    assert_eq!(shopping.tags, ["archived"]);
    assert_eq!(told(&read.warnings), ["simplified underline"]);
}

/// An id of Notion's.
fn id(number: u32) -> String {
    format!("{number:a>32x}")
}

#[test]
fn notion_pages_with_subpages_properties_databases_and_links() {
    let team = format!("Team {}", id(1));
    let page = format!(
        "# Team wiki with a very long title\n\nOwner: Sam\nCreated: January 15, 2024 10:30 AM\n\
         Tags: wiki, team\n\nSee [Tasks](Team%20{0}/Tasks%20{1}.md) and [db](Team%20{0}/Board%20{2}.csv).",
        id(1),
        id(2),
        id(3)
    );
    let tasks = format!(
        "# Tasks\n\n![chart](Tasks%20{}/chart.png)\n[out](https://www.notion.so/x)",
        id(2)
    );
    let read = read(
        export(
            "Export.zip",
            &[
                (&format!("{team}.md"), page.as_bytes()),
                (&format!("{team}/Tasks {}.md", id(2)), tasks.as_bytes()),
                (&format!("{team}/Tasks {}/chart.png", id(2)), &[3]),
                (
                    &format!("{team}/Board {}.csv", id(3)),
                    b"Name,Status\n\"Fix, then ship\",Done\nPlan,\"To do\"\n",
                ),
                (&format!("{team}/Board {}_all.csv", id(3)), b"Name,Status\n"),
                (
                    &format!("{team}/Board {}/Plan {}.md", id(3), id(4)),
                    b"# Plan\n\nStatus: To do\n\nSteps",
                ),
            ],
        ),
        "notion",
    );
    let wiki = note(&read, "Team wiki with a very long title");
    assert_eq!(wiki.key, id(1));
    assert_eq!(wiki.folder.as_ref(), Some(&team));
    assert_eq!(wiki.tags, ["wiki", "team"]);
    assert_eq!(wiki.created, local(&[2024, 1, 15, 10, 30]));
    assert!(wiki.body.contains("- **Owner:** Sam"));
    assert!(wiki.body.contains("See [[Tasks]] and [[Board|db]]."));
    let tasks = note(&read, "Tasks");
    // its folder has only its picture, so it is none of its own
    assert_eq!(tasks.folder.as_ref(), Some(&team));
    assert!(tasks.body.contains("![chart](attachments/chart.png)"));
    assert_eq!(
        note(&read, "Board").body,
        "| Name | Status |\n| --- | --- |\n| Fix, then ship | Done |\n| Plan | To do |"
    );
    let board = format!("{team}/Board {}", id(3));
    assert_eq!(note(&read, "Plan").folder.as_ref(), Some(&board));
    assert_eq!(folder_names(&read), ["Team", "Board"]);
    assert_eq!(told(&read.warnings), ["simplified database"]);
}

#[test]
fn the_zips_notion_splits_an_export_into_are_no_folders() {
    let top = format!("Export-Part-1.zip/Top {}", id(5));
    let read = read(
        export(
            "Export.zip",
            &[
                (&format!("{top}.md"), b"# Top"),
                (&format!("{top}/Child {}.md", id(6)), b"# Child"),
            ],
        ),
        "notion",
    );
    let [folder] = &read.model.folders[..] else {
        panic!("one folder")
    };
    assert_eq!((folder.key.as_str(), folder.name.as_str()), (&*top, "Top"));
    assert_eq!(folder.parent, None);
    assert_eq!(note(&read, "Top").folder, Some(top));
}

#[test]
fn simplenote_with_its_trash() {
    let notes = json!({
        "activeNotes": [
            {
                "id": "s1",
                "content": "Groceries\r\n\r\n- eggs, see [Old](simplenote://note/s2)",
                "creationDate": "2021-02-03T04:05:06.000Z",
                "lastModified": "2022-01-01T00:00:00.000Z",
                "pinned": true,
                "tags": ["home"],
            },
        ],
        "trashedNotes": [
            { "id": "s2", "content": "Old", "creationDate": "2020-01-01T00:00:00.000Z" },
        ],
    });
    let read = read(
        export(
            "notes.zip",
            &[("source/notes.json", notes.to_string().as_bytes())],
        ),
        "simplenote",
    );
    let groceries = note(&read, "Groceries");
    assert_eq!(groceries.key, "s1");
    assert_eq!(groceries.body, "- eggs, see [[Old]]");
    assert_eq!(groceries.tags, ["home"]);
    assert!(groceries.pinned);
    assert_eq!(groceries.created, utc(&[2021, 2, 3, 4, 5, 6]));
    assert!(note(&read, "Old").trashed);
}

#[test]
fn standard_notes_with_tags_super_notes_files_and_encrypted_items() {
    let text = |text: &str| json!({ "type": "text", "text": text });
    let document = json!({ "root": { "children": [
        { "type": "heading", "tag": "h2", "children": [text("Plan")] },
        { "type": "paragraph", "children": [
            { "type": "text", "text": "bold", "format": 1 },
            text(" and "),
            { "type": "link", "url": "https://e.org", "children": [text("link")] },
        ]},
        { "type": "list", "listType": "check", "children": [
            { "type": "listitem", "checked": true, "children": [text("done")] },
        ]},
        { "type": "collapsible-container", "children": [text("inside")] },
    ]}});
    let backup = json!({ "version": "004", "items": [
        {
            "uuid": "n1",
            "content_type": "Note",
            "created_at": "2023-01-01T00:00:00Z",
            "updated_at": "2023-02-01T00:00:00Z",
            "content": {
                "title": "Plain",
                "text": "hello",
                "appData": { "org.standardnotes.sn": { "pinned": true, "archived": true } },
            },
        },
        {
            "uuid": "n2",
            "content_type": "Note",
            "created_at": "2023-01-01T00:00:00Z",
            "content": {
                "title": "Super",
                "noteType": "super",
                "text": document.to_string(),
                "trashed": true,
            },
        },
        {
            "uuid": "t1",
            "content_type": "Tag",
            "content": {
                "title": "work",
                "references": [{ "uuid": "n1", "content_type": "Note" }],
            },
        },
        { "uuid": "f1", "content_type": "SN|FileItem", "content": { "name": "scan.pdf" } },
        { "uuid": "x1", "content_type": "Note", "content": "004:sealed" },
        { "uuid": "d1", "content_type": "Note", "deleted": true },
    ]});
    let name = "Standard Notes Backup - Jan 1.txt";
    let read = read(
        export(name, &[(name, backup.to_string().as_bytes())]),
        "standard-notes",
    );
    let plain = note(&read, "Plain");
    assert_eq!(plain.key, "n1");
    assert_eq!(plain.tags, ["work", "archived"]);
    assert!(plain.pinned);
    assert_eq!(plain.updated, utc(&[2023, 2, 1]));
    let rich = note(&read, "Super");
    assert!(rich.trashed);
    assert_eq!(
        rich.body,
        "## Plan\n\n**bold** and [link](https://e.org)\n\n- [x] done\n\ninside"
    );
    assert_eq!(
        told(&read.warnings),
        [
            "encrypted x1",
            "fileMissing scan.pdf",
            "simplified collapsible-container",
        ]
    );
}

#[test]
fn apple_notes_as_markdown_and_as_the_copy_of_icloud() {
    let markdown = read(
        export(
            "Notes",
            &[
                ("Recipes/Soup.md", b"# Soup\n![](Attachments/pot.jpeg)"),
                ("Recipes/Attachments/pot.jpeg", &[1]),
            ],
        ),
        "apple-notes",
    );
    assert_eq!(files(note(&markdown, "Soup")), ["pot.jpeg"]);
    assert_eq!(folder_names(&markdown), ["Recipes"]);
    let copy = read(
        export(
            "iCloud",
            &[
                ("iCloud Notes/Notes/Ideas/Walk.txt", b"go outside"),
                ("iCloud Notes/Notes/Ideas/Seeds.txt", b"Seeds\n\nbeans"),
            ],
        ),
        "apple-notes",
    );
    assert_eq!(note(&copy, "Walk").body, "go outside");
    // the title is not said twice
    assert_eq!(note(&copy, "Seeds").body, "beans");
}

#[test]
fn files_that_are_no_text_are_left_out_and_older_text_is_read() {
    let mut binary = [0; 2000];
    binary[5] = 0xff;
    let read = read(
        zipped(&[
            ("latin.md", b"# Caf\xe9\ncr\xe8me"),
            ("junk.md", &binary),
            ("plain.md", b"# Plain\ntext"),
            ("noext", b"what"),
            ("shot.png", &[1]),
            ("../escape.md", b"out"),
        ]),
        "markdown",
    );
    assert_eq!(titles(&read), ["Café", "Plain"]);
    assert_eq!(note(&read, "Café").body, "crème");
    assert_eq!(
        told(&read.warnings),
        [
            "fileLeftOut ../escape.md",
            "fileLeftOut noext",
            "fileLeftOut shot.png",
            "unreadable junk.md",
        ]
    );
}

#[test]
fn one_damaged_letter_does_not_make_it_older_text() {
    let mut text = "# Note\n\nÉté à Zürich, naïve.\n".as_bytes().to_vec();
    text.push(0xff);
    let read = read(export("Export.zip", &[("Note.md", &text)]), "markdown");
    assert_eq!(note(&read, "Note").body, "Été à Zürich, naïve.\n\u{fffd}");
    assert_eq!(told(&read.warnings), ["damaged Note.md"]);
}
