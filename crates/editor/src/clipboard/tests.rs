// SPDX-License-Identifier: AGPL-3.0-or-later

//! What the clipboard holds after a copy in the apps people copy from, cut
//! down to what matters.

use super::{from_html, from_plain, looks_like_markdown};

fn html(html: &str) -> String {
    from_html(html, None)
}

#[test]
fn chrome_with_its_computed_styles() {
    let page = "<html>\r\n<body>\r\n<!--StartFragment--><meta charset='utf-8'>\
        <h2 style=\"font-weight: 600; color: rgb(31, 35, 40);\">Garden plan</h2>\
        <p style=\"font-weight: 400;\">Order <strong style=\"font-weight: 600;\">cedar</strong> \
        posts &amp; <em>two</em> gates, see <a href=\"https://example.org/list?a=1&amp;b=2\" \
        style=\"text-decoration: underline;\">the list</a>.<br>Call <code>pnpm\n lint</code>.</p>\
        <ol start=\"3\"><li>dig</li><li>plant<ul><li>roses</li></ul></li></ol>\
        <blockquote><p>One</p><p>Two</p></blockquote><hr><!--EndFragment-->\r\n</body>\r\n</html>";
    let note = "## Garden plan\n\nOrder **cedar** posts & *two* gates, see \
        [the list](https://example.org/list?a=1&b=2).  \nCall `pnpm lint`.\n\n\
        3. dig\n4. plant\n   - roses\n\n> One\n>\n> Two\n\n---";
    assert_eq!(html(page), note);
}

#[test]
fn a_piece_of_a_line_stays_one() {
    let page = "Version:0.9\r\nStartHTML:0000000105\r\nEndHTML:0000000300\r\n\
        StartFragment:0000000141\r\nEndFragment:0000000264\r\nSourceURL:https://example.org/\r\n\
        <html>\r\n<body>not this<!--StartFragment--><span style=\"font-weight: 400; display: \
        inline !important; float: none;\">posts from </span><b>Anna</b>\
        <br class=\"Apple-interchange-newline\"><!--EndFragment--></body>\r\n</html>";
    assert_eq!(html(page), "posts from **Anna**");
    assert_eq!(html("<table><tr><td>42</td></tr></table>"), "42");
}

#[test]
fn firefox_and_wikipedia() {
    let page = "<p><b>Cedar</b> is a <a href=\"/wiki/Tree\" title=\"Tree\">tree</a>.\
        <sup id=\"cite_ref-1\" class=\"reference\"><a href=\"#cite_note-1\"><span>[</span>1\
        <span>]</span></a></sup> It is 30&#8211;40&#160;m high.</p>\n\
        <h2 id=\"Uses\">Uses</h2><span class=\"mw-editsection\" style=\"display:none\">edit</span>\n\
        <figure><img src=\"//upload.example.org/a.jpg\" alt=\"A tree\"><figcaption>In \
        spring</figcaption></figure>\n<style>.mw-parser-output .x{color:red}</style>";
    let note = "**Cedar** is a [tree](/wiki/Tree).[\\[1\\]](#cite_note-1) It is 30–40\u{a0}m \
        high.\n\n## Uses\n\n![A tree](https://upload.example.org/a.jpg)\n\nIn spring";
    assert_eq!(html(page), note);
}

/// An item as Word writes it, `level` deep.
fn word_item(level: u8, marker: &str, words: &str) -> String {
    format!(
        "<p class=MsoListParagraphCxSpMiddle style='margin-left:36.0pt;text-indent:-18.0pt;\
         mso-list:l0 level{level} lfo1'><![if !supportLists]><span style='font-family:Symbol'>\
         <span style='mso-list:Ignore'>{marker}<span style='font:7.0pt \"Times New Roman\"'>\
         &nbsp;&nbsp;&nbsp; </span></span></span><![endif]>{words}<o:p></o:p></p>\r\n"
    )
}

#[test]
fn word_with_its_lists() {
    let page = [
        "<html xmlns:o=\"urn:schemas-microsoft-com:office:office\"><head><title>Plan</title>\
         <!--[if gte mso 9]><xml><o:x>no</o:x></xml><![endif]--><style><!-- /* Fonts */ \
         @font-face {font-family:Symbol;} p.MsoNormal, li.MsoNormal {margin:0cm;} \
         span.Strong1 {font-weight:bold;} --></style></head><body lang=FR><!--StartFragment-->\
         <p class=MsoNormal>For\r\n<span class=Strong1>Monday</span></p>\
         <p class=MsoNormal><o:p>&nbsp;</o:p></p>",
        &word_item(1, "·", "posts"),
        &word_item(2, "o", "cedar"),
        &word_item(1, "·", "gates"),
        "<p class=MsoNormal>Then</p>",
        &word_item(1, "1.", "dig"),
        &word_item(1, "2.", "plant")
            .replace("<![", "<!--[")
            .replace("]>", "]-->"),
        "<!--EndFragment--></body></html>",
    ]
    .concat();
    let note = "For **Monday**\n\n\n\n- posts\n  - cedar\n- gates\n\nThen\n\n1. dig\n2. plant";
    assert_eq!(html(&page), note);
}

#[test]
fn word_on_the_web() {
    let item = |list: &str, level: u8, words: &str| {
        format!(
            "<div class=\"ListContainerWrapper\"><{list} class=\"BulletListStyle1\"><li \
             data-aria-level=\"{level}\" class=\"OutlineElement\"><p class=\"Paragraph\"><span \
             class=\"NormalTextRun\">{words}</span><span class=\"EOP\">&nbsp;</span></p></li>\
             </{list}></div>"
        )
    };
    let page = item("ul", 1, "posts") + &item("ul", 2, "cedar") + &item("ul", 1, "gates");
    assert_eq!(html(&page), "- posts\n  - cedar\n- gates");
}

#[test]
fn google_docs() {
    let page = "<meta charset='utf-8'><b style=\"font-weight:normal;\" id=\"docs-internal-guid-1\">\
        <h1 dir=\"ltr\"><span style=\"font-weight:400;white-space:pre-wrap;\">Week</span></h1>\
        <p dir=\"ltr\"><span style=\"font-weight:700;font-style:italic;white-space:pre-wrap;\">Call \
        </span><span style=\"font-weight:400;text-decoration:line-through;\">Anna</span></p><br />\
        <ul><li dir=\"ltr\" role=\"checkbox\" aria-checked=\"false\"><img src=\"data:image/png;\
        base64,iVBO\" alt=\"unchecked\" /><p role=\"presentation\">Pay</p></li><li role=\"checkbox\" \
        aria-checked=\"true\"><p role=\"presentation\">Dig</p></li></ul><p>And</p>\
        <ul><li aria-level=\"1\"><p>one</p></li><ul><li aria-level=\"2\"><p>two</p></li></ul></ul></b>";
    let note = "# Week\n\n***Call*** ~~Anna~~\n\n\n\n- [ ] Pay\n- [x] Dig\n\nAnd\n\n- one\n  - two";
    assert_eq!(html(page), note);
}

#[test]
fn checkboxes_of_other_apps() {
    let note = "- [ ] call\n- [x] pay";
    let github = "<ul class=\"contains-task-list\"><li class=\"task-list-item\"><input \
        type=\"checkbox\" disabled=\"\"> call</li><li><p><input type=\"checkbox\" checked=\"\"> \
        pay</p></li></ul>";
    let notion = "<ul><li>[ ] call</li><li>[x] pay</li></ul>";
    let ours = "<ul data-type=\"taskList\"><li data-checked=\"false\"><label><input \
        type=\"checkbox\"><span></span></label><div><p>call</p></div></li><li data-checked=\"true\">\
        <label><input type=\"checkbox\" checked></label><div><p>pay</p></div></li></ul>";
    let lines = "<div><input type=checkbox> call</div><div><input type=checkbox checked>pay</div>";
    for page in [github, notion, ours, lines] {
        assert_eq!(html(page), note, "{page}");
    }
}

#[test]
fn libreoffice() {
    let page = "<!DOCTYPE html PUBLIC \"-//W3C//DTD HTML 4.0 Transitional//EN\">\n<html>\n<head>\n\
        <title></title>\n<style type=\"text/css\">\n@page { size: 21cm 29.7cm }\n\
        p { line-height: 115% }\n</style>\n</head>\n<body lang=\"fr-FR\" dir=\"ltr\"><p \
        align=\"left\">\nThe <u>posts</u> arrive\n<font face=\"Arial, sans-serif\"><b>Friday</b>\
        </font></p>\n<p><br/>\n\n</p>\n<ul>\n\t<li><p>cedar</p></li>\n\t<li><p>oak</p></li>\n</ul>\n\
        </body>\n</html>";
    let note = "The <u>posts</u> arrive **Friday**\n\n\n\n- cedar\n- oak";
    assert_eq!(html(page), note);
}

#[test]
fn code_keeps_its_lines() {
    let vscode = "<meta charset='utf-8'><div style=\"color: #cccccc;font-family: Consolas, \
        'Courier New', monospace;font-weight: normal;white-space: pre;\"><div><span \
        style=\"color: #569cd6;\">fn</span><span> main() {</span></div><div>&#160;   run(\"*\");\
        </div><br><div>}</div></div>";
    assert_eq!(html(vscode), "```\nfn main() {\n    run(\"*\");\n\n}\n```");
    let github = "<div class=\"highlight highlight-source-rust\"><pre>let a = \
        <span class=\"pl-c1\">1</span>;\n// ```\n</pre></div>";
    assert_eq!(html(github), "````rust\nlet a = 1;\n// ```\n````");
    let item = "<ul><li>run<pre><code class=\"language-sh\">a\n\nb</code></pre></li></ul>";
    assert_eq!(html(item), "- run\n\n  ```sh\n  a\n\n  b\n  ```");
    // a part of a block, as Chrome gives it
    let part = "<span style=\"font-family: monospace; white-space: pre;\">if a:\n    b()</span>";
    assert_eq!(html(part), "```\nif a:\n    b()\n```");
}

#[test]
fn gmail() {
    let page = "<div dir=\"ltr\">Hi Anna,<div><br></div><div>The posts arrive&nbsp;<b>Friday</b>.\
        </div><div>Marc</div></div><img src=\"https://t.example/p.gif\" width=\"1\" height=\"1\">\
        <br><blockquote class=\"gmail_quote\"><div>When?<br><br>Anna \
        <img data-emoji=\"🌱\" alt=\"🌱\" src=\"https://fonts.example/1.png\"></div></blockquote>";
    let note = "Hi Anna,\n\n\n\nThe posts arrive\u{a0}**Friday**.\n\nMarc\n\n\n\n\
        > When?\n>\n>\n>\n> Anna 🌱";
    assert_eq!(html(page), note);
}

#[test]
fn tables() {
    let named = "<table><thead><tr><th><b>Wood</b></th><th align=right>Price</th></tr></thead>\
        <tbody><tr><td>a|b</td><td><code>x|y</code></td></tr></tbody></table>";
    let note = "| Wood | Price |\n| --- | ---: |\n| a\\|b | `x\\|y` |";
    assert_eq!(html(named), note);
    // Excel, and cells over several rows and columns
    let sheet = "<table border=0><!--StartFragment--> <col width=64><tr height=20><td rowspan=2>\
        <p>oak</p><p>old</p></td><td>1</td></tr><tr><td>2</td></tr><tr><td colspan=2>sum\
        <ul><li>a</li></ul></td></tr><!--EndFragment--></table>";
    let note = "| | |\n| --- | --- |\n| oak<br>old | 1 |\n| | 2 |\n| sum<br>- a | |";
    assert_eq!(html(sheet), note);
    let layout = "<table><tr><td><table><tr><td>a</td><td>b</td></tr></table></td><td>c</td></tr>\
        </table>";
    assert_eq!(html(layout), "| | |\n| --- | --- |\n| a | b |\n\nc");
}

#[test]
fn only_what_leads_somewhere_is_a_link() {
    let links = [
        ("<a href=\"java\nscript:run()\">run</a>", "run"),
        ("<a href=\"file:///C:/a.txt\">file</a>", "file"),
        (
            "<a href=\"mailto:anna@example.org\">mail</a>",
            "[mail](mailto:anna@example.org)",
        ),
        ("<a href=\"notes/a (1).md\">a</a>", "[a](<notes/a (1).md>)"),
        (
            "<a href=\"https://a.org/x_y\">https://a.org/x_y</a>",
            "<https://a.org/x_y>",
        ),
        ("wow!<a href=\"/a\"> a]</a>", "wow! [a\\]](/a)"),
        ("wow!<a href=\"/a\">a</a>", "wow\\![a](/a)"),
        (
            "Plan<a class=anchor href=\"#plan\"><svg><title>x</title></svg></a>",
            "Plan",
        ),
        ("<img src=\"data:image/png;base64,AA\" alt=\"a\">b", "b"),
        (
            "<img src=\"https://a.org/b.png\" alt=\"A [b]\">",
            "![A \\[b\\]](https://a.org/b.png)",
        ),
    ];
    for (page, note) in links {
        assert_eq!(html(page), note);
    }
}

#[test]
fn marks_stand_where_they_are_read() {
    let marks = [
        ("in<b>si</b>de", "in**si**de"),
        ("<b>Note:</b>text", "**Note**:text"),
        ("f<b>(x)</b>y", "f(**x**)y"),
        ("a<b> b </b>c", "a **b** c"),
        ("<b>a</b> <b>b</b>", "**a b**"),
        ("<b>a<br>b</b>", "**a**  \n**b**"),
        ("<b>a <i>b</i></b><i> c</i>", "**a *b*** *c*"),
        ("<h1><b>All of it</b></h1>", "# All of it"),
        ("<code>a``b`</code>", "``` a``b` ```"),
        (
            "<b style=\"font-weight:400\">a</b><span style=\"font-style:italic\">b</span>",
            "a*b*",
        ),
        (
            "<style>.k{text-decoration:underline}</style><i class=k>b</i>",
            "<u>*b*</u>",
        ),
    ];
    for (page, note) in marks {
        assert_eq!(html(page), note, "{page}");
    }
}

#[test]
fn signs_that_were_words_stay_words() {
    let words = [
        (
            "a * b, 2*3, snake_case, _x_",
            "a * b, 2\\*3, snake_case, \\_x\\_",
        ),
        (
            "&lt;b&gt; x &lt; y, R&amp;D, &amp;copy;",
            "\\<b> x < y, R&D, \\&copy;",
        ),
        ("C:\\Users\\*", "C:\\Users\\\\\\*"),
        ("$5 and $6, $x$", "\\$5 and \\$6, \\$x\\$"),
        (
            "$5 and $6 at 12:30:45 :smile:",
            "$5 and $6 at 12:30:45 \\:smile:",
        ),
        ("# a", "\\# a"),
        ("#a", "#a"),
        ("1986. A year", "1986\\. A year"),
        ("a<br>--- | ---", "a  \n\\--- | ---"),
        (
            "&eacute;&#233;&#xE9;&#146;&nbsp;x&bogus;&copy",
            "ééé’\u{a0}x\\&bogus;©",
        ),
    ];
    for (page, note) in words {
        assert_eq!(html(&format!("<p>{page}</p>")), note);
    }
    assert_eq!(html("<h2>C #</h2>"), "## C \\#");
}

#[test]
fn lists_that_touch_stay_apart() {
    assert_eq!(
        html("<ul><li>a</li></ul><br><ul><li>b</li></ul>"),
        "- a\n\n\n\n* b"
    );
    assert_eq!(
        html("<ol><li>a</li></ol><ol start=2><li>b</li></ol>"),
        "1. a\n2. b"
    );
    assert_eq!(
        html("<ul><li>a<ol start=2><li>b</li></ol></li></ul>"),
        "- a\n\n  2. b"
    );
    assert_eq!(html("<li>a<li>b"), "- a\n- b");
    assert_eq!(html("<ul><li><hr></li></ul>"), "- ***");
}

#[test]
fn a_copy_from_a_note() {
    let page = "<p data-pm-slice=\"1 1 []\">See <a data-wiki data-target=\"Garden\" \
        data-heading=\"May\" href=\"#\">Garden</a> <code data-math-inline>$x_1$</code></p>\
        <details><summary>More</summary><p>in</p></details><p><img src=\"attachments/a.png\"></p>\
        <pre data-math-block>$$\n\\frac12\n$$</pre>";
    let note = "See [[Garden#May]] $x_1$\n\n<details>\n<summary>More</summary>\n\nin\n\n\
        </details>\n\n![](attachments/a.png)\n\n$$\n\\frac12\n$$";
    assert_eq!(from_html(page, Some("See\n\nmore")), note);
}

#[test]
fn empty_lines_come_from_the_text_beside() {
    let page = "<p>One</p><p>Two</p><ul><li>a</li><li>b</li></ul><p></p><p>Three</p>";
    let with = |plain| from_html(page, Some(plain));
    assert_eq!(with("One\nTwo\na\nb\nThree"), html(page));
    assert_eq!(
        with("One\r\n\r\nTwo\r\n  • a\r\n  • b\r\n\r\n\r\nThree"),
        "One\n\n\n\nTwo\n\n- a\n- b\n\n\n\n\n\nThree"
    );
    // one the page has and the text has not is taken out
    let page = "<div>One</div><div><br></div><div>Two</div><div>Three</div>";
    assert_eq!(
        from_html(page, Some("One\nTwo\n\nThree")),
        "One\n\nTwo\n\n\n\nThree"
    );
}

#[test]
fn plain_text_reads_as_it_was() {
    assert_eq!(from_plain("Milk\r\nEggs", true), "Milk\n\nEggs");
    assert_eq!(from_plain("a\n\nb\n", true), "a\n\n\n\nb\n\n");
    assert_eq!(
        from_plain("- a\n# b\n**c**", true),
        "\\- a\n\n\\# b\n\n\\*\\*c\\*\\*"
    );
    assert_eq!(
        from_plain("\tx\n  y", true),
        "\u{a0}\u{a0}\u{a0}\u{a0}x\n\n\u{a0}\u{a0}y"
    );
    assert_eq!(from_plain("a\nb\n\nc", false), "a\\\nb\n\nc");
}

#[test]
fn markdown_is_known_from_text() {
    let markdown = [
        "# A title",
        "Intro\n\n## Part two",
        "- one\r\n- two",
        "1. first",
        "> quoted",
        "```js\nlet a\n```",
        "| a | b |",
        "some **bold** words",
        "a ~~struck~~ word",
        "run `pnpm lint` first",
        "see [the docs](https://example.org)",
        "see [[Garden log]]",
        "---",
        "* * *",
    ];
    let text = [
        "",
        "Just a sentence.",
        "Two lines\nof plain text",
        "A price of 5 * 3 = 15",
        "#hashtag without a space",
        "an email@example.org and a path/to/file",
        "2 ** 3 ** 4",
        "a[0](b c) [[]] -5",
        "    # code",
    ];
    for text in markdown {
        assert!(looks_like_markdown(text), "{text}");
    }
    for text in text {
        assert!(!looks_like_markdown(text), "{text}");
    }
}

#[test]
fn a_broken_page_is_read_to_its_end() {
    let deep = "<div><ul><li><b>".repeat(50_000) + "x";
    assert!(html(&deep).ends_with("**x**"));
    for page in [
        "<",
        "<a href=\"",
        "<!--",
        "</",
        "&#",
        "<p>a</b></p></p>",
        "<td>",
        "<style>",
    ] {
        html(page);
    }
    assert_eq!(html("a < b <p>c</p></div>d"), "a < b\n\nc\n\nd");
}
