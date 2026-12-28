// SPDX-License-Identifier: AGPL-3.0-or-later

//! The apps whose notes are HTML or XML, and Joplin, Day One and Roam.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use serde_json::json;

use super::*;
use crate::dates::Moment;

fn utc(numbers: &[i64]) -> Option<i64> {
    Moment::of(numbers).utc()
}

#[test]
fn evernote_with_boxes_files_links_and_encrypted_parts() {
    let png = [137, 80, 78, 71, 1, 2, 3];
    let pdf = b"%PDF-1.4 tiny";
    let hash = |bytes: &[u8]| format!("{:x}", md5::compute(bytes));
    let enex = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE en-export SYSTEM "http://xml.evernote.com/pub/evernote-export4.dtd">
<en-export export-date="20250101T000000Z" application="Evernote">
  <note>
    <title>Trip plan</title>
    <created>20240115T103000Z</created>
    <updated>20240116T090000Z</updated>
    <tag>travel</tag><tag>2024</tag>
    <note-attributes><source-url>https://example.com/trip</source-url></note-attributes>
    <content><![CDATA[<?xml version="1.0" encoding="UTF-8"?><!DOCTYPE en-note SYSTEM "http://xml.evernote.com/pub/enml2.dtd">
<en-note><div><b>Pack</b> list</div><div><en-todo checked="true"/>passport</div><div><en-todo/>tickets</div>
<div><en-media type="image/png" hash="{}"/></div><div><en-media type="application/pdf" hash="{}"/></div>
<div>See <a href="evernote:///view/1/s1/abc/abc/">Packing tips</a> and <a href="evernote:///view/1/s1/x/x/">Gone note</a></div>
<en-crypt cipher="AES">secret</en-crypt><div><en-media type="image/png" hash="00000000000000000000000000000000"/></div></en-note>]]></content>
    <resource><data encoding="base64">{}</data><mime>image/png</mime><resource-attributes><file-name>map.png</file-name></resource-attributes></resource>
    <resource><data encoding="base64">
{}
</data><mime>application/pdf</mime></resource>
  </note>
  <note><title>Packing tips</title><created>20230101T000000Z</created><content><![CDATA[<en-note>Roll clothes</en-note>]]></content></note>
</en-export>"#,
        hash(&png),
        hash(pdf),
        STANDARD.encode(png),
        STANDARD.encode(pdf)
    );
    let read = read(
        export("Travel.enex", &[("Travel.enex", enex.as_bytes())]),
        "evernote",
    );
    let trip = note(&read, "Trip plan");
    assert_eq!(trip.key, "Travel.enex\nTrip plan\n20240115T103000Z");
    assert_eq!(trip.created, utc(&[2024, 1, 15, 10, 30]));
    assert_eq!(trip.updated, utc(&[2024, 1, 16, 9]));
    assert_eq!(trip.tags, ["travel", "2024"]);
    let lines = [
        "**Pack** list",
        "- [x] passport\n- [ ] tickets",
        "![map](attachments/map.png)",
        "[file.pdf](attachments/file.pdf)",
        "See [[Packing tips]] and [[Gone note]]",
        "<https://example.com/trip>",
    ];
    assert_eq!(trip.body, lines.join("\n\n"));
    let contents: Vec<_> = trip.files.iter().map(|file| &file.content).collect();
    assert_eq!(files(trip), ["map.png", "file.pdf"]);
    assert_eq!(
        contents,
        [
            &crate::model::Content::Bytes(png.to_vec()),
            &crate::model::Content::Bytes(pdf.to_vec())
        ]
    );
    assert_eq!(
        told(&read.warnings),
        [
            "encrypted",
            "fileMissing image/png",
            "linkMissing Gone note"
        ]
    );
    assert!(read.model.folders.is_empty());
}

#[test]
fn the_checklists_of_evernote_10() {
    let enex = "<?xml version=\"1.0\" encoding=\"UTF-8\"?><en-export><note><title>List</title>\
        <content><![CDATA[<en-note><div>Call <en-todo/>Anna <en-todo checked=\"true\"/>Marc</div>\
        <p>or</p><ul style=\"--en-todo:true;\"><li style=\"--en-checked:false;\">\
        <div>train</div></li><li style=\"--en-checked:true;\"><div>beans</div></li></ul></en-note>]]>\
        </content></note></en-export>";
    let read = read(export("a.enex", &[("a.enex", enex.as_bytes())]), "evernote");
    // and the older boxes, two of them in one line
    let body = "- [ ] Call Anna\n- [x] Marc\n\nor\n\n- [ ] train\n- [x] beans";
    assert_eq!(note(&read, "List").body, body);
}

#[test]
fn each_notebook_of_several_is_a_folder() {
    let one = |title: &str| {
        format!(
            "<en-export><note><title>{title}</title><content><![CDATA[<en-note>x</en-note>]]>\
             </content></note></en-export>"
        )
    };
    let read = read(
        export(
            "export",
            &[
                ("Work.enex", one("A").as_bytes()),
                ("Home.enex", one("B").as_bytes()),
                ("Broken.enex", b"<en-export><note>"),
            ],
        ),
        "evernote",
    );
    let mut names = folder_names(&read);
    names.sort_unstable();
    assert_eq!(names, ["Broken", "Home", "Work"]);
    assert_eq!(note(&read, "A").folder.as_deref(), Some("Work.enex"));
    assert_eq!(told(&read.warnings), ["unreadable Broken.enex"]);
}

#[test]
#[expect(clippy::too_many_lines, reason = "one export, item by item")]
fn joplin_folders_html_notes_files_tags_and_trash() {
    let id = |number: u32| format!("{number:032x}");
    let item = |title: &str, body: &str, fields: &[(&str, &str)]| {
        let body = if body.is_empty() {
            String::new()
        } else {
            format!("{body}\n\n")
        };
        let fields: Vec<_> = fields.iter().map(|(k, v)| format!("{k}: {v}")).collect();
        format!("{title}\n\n{body}{}", fields.join("\n"))
    };
    let plan = format!(
        "See [the list](:/{}) and ![chart](:/{})\n[gone](:/{})",
        id(4),
        id(5),
        id(9)
    );
    let list = format!("<p>Milk <b>and</b> <img src=\":/{}\"></p>", id(5));
    let items = [
        (
            1,
            item("Projects", "", &[("parent_id", ""), ("type_", "2")]),
        ),
        (2, item("Sub", "", &[("parent_id", &id(1)), ("type_", "2")])),
        (
            3,
            item(
                "Plan",
                &plan,
                &[
                    ("parent_id", &id(2)),
                    ("created_time", "2023-01-01T10:00:00.000Z"),
                    ("updated_time", "2023-01-02T10:00:00.000Z"),
                    ("user_created_time", "2022-12-31T10:00:00.000Z"),
                    ("user_updated_time", "2023-01-02T10:00:00.000Z"),
                    ("is_todo", "0"),
                    ("markup_language", "1"),
                    ("type_", "1"),
                ],
            ),
        ),
        (
            4,
            item(
                "List",
                &list,
                &[
                    ("parent_id", &id(1)),
                    ("is_todo", "1"),
                    ("todo_completed", "1700000000000"),
                    ("markup_language", "2"),
                    ("deleted_time", "0"),
                    ("type_", "1"),
                ],
            ),
        ),
        (
            5,
            item(
                "chart.png",
                "",
                &[
                    ("mime", "image/png"),
                    ("file_extension", "png"),
                    ("type_", "4"),
                ],
            ),
        ),
        (6, item("work", "", &[("type_", "5")])),
        (
            7,
            item(
                "",
                "",
                &[("note_id", &id(3)), ("tag_id", &id(6)), ("type_", "6")],
            ),
        ),
        (
            8,
            item(
                "Old",
                "gone",
                &[
                    ("parent_id", ""),
                    ("deleted_time", "2024-01-01T00:00:00.000Z"),
                    ("type_", "1"),
                ],
            ),
        ),
        (
            10,
            item("", "", &[("encryption_applied", "1"), ("type_", "1")]),
        ),
    ];
    let paths: Vec<_> = items
        .iter()
        .map(|(at, text)| (format!("{}.md", id(*at)), text))
        .collect();
    let mut all: Vec<(&str, &[u8])> = paths
        .iter()
        .map(|(path, text)| (path.as_str(), text.as_bytes()))
        .collect();
    let picture = format!("resources/{}.png", id(5));
    all.push((&picture, &[1, 2]));

    let read = read(export("export.jex", &all), "joplin");
    let plan = note(&read, "Plan");
    assert_eq!(plan.key, id(3));
    assert_eq!(plan.folder, Some(id(2)));
    assert_eq!(plan.tags, ["work"]);
    assert_eq!(plan.created, utc(&[2022, 12, 31, 10]));
    assert_eq!(
        plan.body,
        "See [[List|the list]] and ![chart](attachments/chart.png)\ngone"
    );
    let list = note(&read, "List");
    assert_eq!(list.tags, ["done"]);
    assert_eq!(list.body, "Milk **and** ![](attachments/chart.png)");
    assert!(note(&read, "Old").trashed);
    let folders = &read.model.folders;
    let folders: Vec<_> = folders
        .iter()
        .map(|f| (f.name.as_str(), f.parent.clone()))
        .collect();
    assert_eq!(folders, [("Projects", None), ("Sub", Some(id(1)))]);
    assert_eq!(
        told(&read.warnings),
        [format!("encrypted {}", id(10)), "linkMissing gone".into()]
    );
}

#[test]
fn keep_with_checklists_labels_and_files_of_another_ending() {
    let shopping = json!({
        "title": "Shopping",
        "listContent": [
            { "text": "eggs", "isChecked": true },
            { "text": "milk", "isChecked": false },
        ],
        "createdTimestampUsec": 1_700_000_000_000_000_u64,
        "userEditedTimestampUsec": 1_700_000_500_000_000_u64,
        "isPinned": true,
        "labels": [{ "name": "home" }],
    });
    let idea = json!({
        "title": "",
        "textContent": "line one\nline two",
        "isArchived": true,
        "isTrashed": true,
        "attachments": [{ "filePath": "photo.jpeg", "mimetype": "image/jpeg" }],
        "annotations": [{ "url": "https://e.org", "title": "E" }],
    });
    let read = read(
        export(
            "takeout.tgz",
            &[
                (
                    "Takeout/Keep/Shopping.json",
                    shopping.to_string().as_bytes(),
                ),
                ("Takeout/Keep/Idea.json", idea.to_string().as_bytes()),
                ("Takeout/Keep/photo.jpg", &[9]),
                ("Takeout/Keep/Labels.txt", b"home"),
            ],
        ),
        "keep",
    );
    let shopping = note(&read, "Shopping");
    assert!(shopping.pinned);
    assert_eq!(shopping.tags, ["home"]);
    assert_eq!(shopping.created, Some(1_700_000_000_000));
    assert_eq!(shopping.updated, Some(1_700_000_500_000));
    assert_eq!(shopping.body, "- [x] eggs\n- [ ] milk");
    let notes = &mut read.model.notes.iter();
    let idea = notes
        .find(|note| note.key.starts_with("Idea.json\n"))
        .unwrap();
    assert_eq!(
        idea.body,
        "line one  \nline two\n\n![](attachments/photo.jpg)\n\n- [E](https://e.org)"
    );
    assert!(idea.trashed);
    assert_eq!(idea.tags, ["archived"]);
}

#[test]
fn html_pages_with_links_and_the_pictures_beside_and_in_them() {
    let home = "<html><head><title>Home</title></head><body><h1>Home</h1><p>Go to \
        <a href=\"sub/about.html\">About us</a>, <a href=\"https://e.org\">web</a>, \
        <a href=\"gone.html\">gone</a></p><img src=\"img/logo.png\">\
        <img src=\"data:image/png;base64,AQID\"><video src=\"clip.mp4\"></video>\
        <details><summary>More</summary><p>hidden</p></details><script>x()</script></body></html>";
    let read = read(
        export(
            "site",
            &[
                ("index.html", home.as_bytes()),
                ("sub/about.html", b"<body><h1>About</h1><p>Text</p></body>"),
                ("img/logo.png", &[1]),
                ("clip.mp4", &[2]),
            ],
        ),
        "html",
    );
    let home = note(&read, "Home");
    let parts = [
        "Go to [[About|About us]], [web](https://e.org), gone",
        "![](attachments/logo.png)![](attachments/image.png)",
        "[clip.mp4](attachments/clip.mp4)",
        "**More**",
        "hidden",
    ];
    assert_eq!(home.body, parts.join("\n\n"));
    assert_eq!(files(home), ["logo.png", "image.png", "clip.mp4"]);
    assert_eq!(note(&read, "About").folder.as_deref(), Some("sub"));
    assert_eq!(
        told(&read.warnings),
        ["dropped script", "linkMissing gone.html"]
    );
}

#[test]
fn notion_html_with_properties_to_dos_and_links() {
    let id = |number: u32| format!("{number:c>32x}");
    let page = |title: &str, body: &str, properties: &str| {
        format!(
            "<html><head><title>{title}</title></head><body><article><header>\
             <h1 class=\"page-title\">{title}</h1>{properties}</header>\
             <div class=\"page-body\">{body}</div></article></body></html>"
        )
    };
    let dir = format!("Home {}", id(1));
    let child = format!("Home%20{}/Child%20{}.html", id(1), id(2));
    let to_do = |state: &str, text: &str| {
        format!(
            "<ul class=\"to-do-list\"><li><div class=\"checkbox checkbox-{state}\"></div> \
             <span>{text}</span><div class=\"indented\"></div></li></ul>"
        )
    };
    let body = [
        format!("<p><a href=\"{child}\">Child</a></p>"),
        to_do("on", "done thing"),
        to_do("off", "open thing"),
        format!("<figure class=\"link-to-page\"><a href=\"{child}\">Child</a></figure>"),
        format!(
            "<figure class=\"image\"><img src=\"Home%20{}/pic.png\"/></figure>",
            id(1)
        ),
        "<table><tr><td>Day</td><td>Place</td></tr><tr><td>Lundi</td><td>Lyon</td></tr></table>"
            .to_owned(),
    ];
    let properties = "<table class=\"properties\"><tr><th>Created</th><td>\
        <time>@March 3, 2024 9:15 AM</time></td></tr><tr><th>Tags</th><td>\
        <span class=\"selected-value\">a</span><span class=\"selected-value\">b c</span></td></tr></table>";
    let read = read(
        export(
            "Export.zip",
            &[
                (
                    &format!("{dir}.html"),
                    page("Home page", &body.concat(), properties).as_bytes(),
                ),
                (
                    &format!("{dir}/Child {}.html", id(2)),
                    page("Child", "<p>hi</p>", "").as_bytes(),
                ),
                (&format!("{dir}/pic.png"), &[1]),
            ],
        ),
        "notion",
    );
    let home = note(&read, "Home page");
    assert_eq!(home.key, id(1));
    assert_eq!(home.tags, ["a", "b c"]);
    assert_eq!(home.created, Moment::of(&[2024, 3, 3, 9, 15]).local());
    let parts = [
        "- Created: March 3, 2024 9:15 AM\n- Tags: a, b c",
        "[[Child]]",
        "- [x] done thing\n- [ ] open thing",
        "[[Child]]",
        "![](attachments/pic.png)",
        "| Day | Place |\n| --- | --- |\n| Lundi | Lyon |",
    ];
    assert_eq!(home.body, parts.join("\n\n"));
    assert_eq!(home.folder.as_ref(), Some(&dir));
    assert_eq!(note(&read, "Child").folder, Some(dir));
}

#[test]
fn an_outline_as_nested_lists() {
    let outline = "<?xml version=\"1.0\"?><opml version=\"2.0\"><head><title>Workflowy</title></head>\
        <body><outline text=\"Plan\"><outline text=\"&lt;b&gt;Step&lt;/b&gt; one\" _note=\"a note\" />\
        <outline text=\"Done\" _complete=\"true\" /></outline></body></opml>";
    let read = read(export("w.opml", &[("w.opml", outline.as_bytes())]), "opml");
    assert_eq!(
        note(&read, "Workflowy").body,
        "- Plan\n  - **Step** one\n    a note\n  - [x] Done"
    );
}

#[test]
fn day_one_with_its_photos() {
    let long = "A morning at the market. ".repeat(6);
    let journal = json!({ "entries": [
        {
            "uuid": "D1",
            "text": "# Beach day\nSwam ![](dayone-moment://P1) ![](dayone-moment://P2)",
            "creationDate": "2024-07-01T10:00:00Z",
            "tags": ["summer"],
            "starred": true,
            "photos": [{ "identifier": "P1", "md5": "abc", "type": "jpeg" }],
        },
        { "uuid": "D2", "text": "Short line\nmore", "creationDate": "2024-07-02T10:00:00Z" },
        { "uuid": "D3", "text": long },
    ]});
    let read = read(
        export(
            "export.zip",
            &[
                ("Journal.json", journal.to_string().as_bytes()),
                ("photos/abc.jpeg", &[1]),
            ],
        ),
        "day-one",
    );
    let beach = note(&read, "Beach day");
    assert_eq!(beach.key, "D1");
    assert!(beach.pinned);
    assert_eq!(beach.tags, ["summer"]);
    assert_eq!(beach.created, utc(&[2024, 7, 1, 10]));
    assert_eq!(beach.body, "Swam ![](attachments/abc.jpeg) ");
    assert_eq!(note(&read, "Short line").body, "more");
    assert_eq!(told(&read.warnings), ["fileMissing P2"]);
    // a first line too long for a title is not cut out of the text
    assert_eq!(read.model.notes[2].body, long);
}

#[test]
fn roam_with_references_and_tasks() {
    let pages = json!([
        {
            "title": "Garden",
            "uid": "pg1",
            "create-time": 1_700_000_000_000_u64,
            "children": [
                { "string": "{{[[TODO]]}} dig #outdoor", "uid": "aaaaaaaaa" },
                {
                    "string": "see [[Seeds]] __soft__ ^^bright^^",
                    "uid": "bbbbbbbbb",
                    "children": [{ "string": "nested", "uid": "ccccccccc" }],
                },
            ],
        },
        {
            "title": "Seeds",
            "children": [
                { "string": "ref ((aaaaaaaaa)) {{[[query]]: x}} #[[two words]]", "uid": "ddddddddd" },
            ],
        },
    ]);
    let read = read(
        export(
            "graph.json",
            &[("graph.json", pages.to_string().as_bytes())],
        ),
        "roam",
    );
    let garden = note(&read, "Garden");
    assert_eq!(garden.key, "pg1");
    assert_eq!(
        garden.body,
        "- [ ] dig #outdoor\n- see [[Seeds]] *soft* bright\n  - nested"
    );
    assert_eq!(garden.tags, ["outdoor"]);
    assert_eq!(garden.created, Some(1_700_000_000_000));
    let seeds = note(&read, "Seeds");
    assert_eq!(seeds.body, "- ref [ ] dig #outdoor  [[two words]]");
    assert_eq!(seeds.tags, ["outdoor", "two words"]);
    assert_eq!(told(&read.warnings), ["dropped {{[[query]]: x}}"]);
}

#[test]
fn tomboy_with_notebooks_and_links() {
    let file = |title: &str, content: &str, tags: &str| {
        format!(
            r#"<?xml version="1.0" encoding="utf-8"?>
<note version="0.3" xmlns:link="http://beatniksoftware.com/tomboy/link" xmlns:size="http://beatniksoftware.com/tomboy/size" xmlns="http://beatniksoftware.com/tomboy">
<title>{title}</title><text xml:space="preserve"><note-content version="0.1">{title}
{content}</note-content></text>
<last-change-date>2024-02-01T10:00:00.0000000+00:00</last-change-date><create-date>2024-01-01T10:00:00.0000000+00:00</create-date>
<tags>{tags}</tags></note>"#
        )
    };
    let ideas = file(
        "Ideas",
        "<bold>Big</bold> one, see <link:internal>Plans</link:internal> and <link:url>e.org</link:url>\n\
         <list><list-item dir=\"ltr\">first</list-item><list-item dir=\"ltr\">second</list-item></list>",
        "<tag>system:notebook:Work</tag><tag>fun</tag>",
    );
    let template = file("Template", "x", "<tag>system:template</tag>");
    let read = read(
        export(
            "notes",
            &[
                ("a.note", ideas.as_bytes()),
                ("b.note", file("Plans", "later", "").as_bytes()),
                ("c.note", template.as_bytes()),
            ],
        ),
        "tomboy",
    );
    let ideas = note(&read, "Ideas");
    assert_eq!(ideas.key, "a");
    assert_eq!(ideas.folder.as_deref(), Some("Work"));
    assert_eq!(ideas.tags, ["fun"]);
    assert_eq!(ideas.created, utc(&[2024, 1, 1, 10]));
    assert_eq!(
        ideas.body,
        "**Big** one, see [[Plans]] and [e.org](https://e.org)\n\n- first\n- second"
    );
    assert_eq!(titles(&read), ["Ideas", "Plans"]);
    assert_eq!(folder_names(&read), ["Work"]);
}
