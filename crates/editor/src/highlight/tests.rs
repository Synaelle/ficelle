// SPDX-License-Identifier: AGPL-3.0-or-later

use super::scan::listed;
use super::{ALIASES, LANGUAGES, Token, colours, language, words};

/// Each coloured stretch of `code` with the first letter of its colour.
fn seen(language: &str, code: &str) -> String {
    let parts: Vec<String> = colours(language, code)
        .into_iter()
        .map(|(range, token)| {
            let letter = match token {
                Token::Keyword => 'K',
                Token::Text => 'T',
                Token::Number => 'N',
                Token::Comment => 'C',
                Token::Title => 'F',
                Token::Deletion => 'D',
                Token::Emphasis => 'E',
                Token::Strong => 'S',
            };
            format!("{letter}‹{}›", &code[range])
        })
        .collect();
    parts.join(" ")
}

#[test]
fn a_language_is_found_by_any_of_its_words() {
    assert_eq!(language("  JS "), Some("javascript"));
    assert_eq!(language("C++"), Some("cpp"));
    assert_eq!(language("html"), Some("xml"));
    assert_eq!(language("js title=\"x\""), None);
    assert_eq!(language(""), None);
    for (_, id) in LANGUAGES.iter().chain(ALIASES) {
        assert_eq!(language(id), Some(*id));
    }
    assert!(colours("cobol", "if 1 then").is_empty());
}

#[test]
fn the_words_of_every_list_are_found() {
    let lists = [
        words::BASH_KEYWORDS,
        words::C_KEYWORDS,
        words::C_TYPES,
        words::CPP_KEYWORDS,
        words::CPP_TYPES,
        words::CSHARP_KEYWORDS,
        words::GO_KEYWORDS,
        words::GO_TYPES,
        words::JAVA_KEYWORDS,
        words::JAVA_TYPES,
        words::JS_KEYWORDS,
        words::TS_KEYWORDS,
        words::KOTLIN_KEYWORDS,
        words::LUA_KEYWORDS,
        words::PHP_KEYWORDS,
        words::PYTHON_KEYWORDS,
        words::PYTHON_TYPES,
        words::RUBY_KEYWORDS,
        words::RUST_KEYWORDS,
        words::RUST_TYPES,
        words::SQL_KEYWORDS,
        words::SQL_TYPES,
        words::SQL_CALLED,
        words::SWIFT_KEYWORDS,
        words::SWIFT_CALLED,
        words::SWIFT_ATTRIBUTES,
        words::POWERSHELL_KEYWORDS,
        words::POWERSHELL_TYPES,
        words::POWERSHELL_VERBS,
    ];
    for list in lists {
        for word in list.split(' ') {
            assert!(listed(list, word, false), "{word}");
            assert!(!listed(list, &format!("{word}~"), false), "{word}~");
        }
        assert!(!listed(list, "", false));
    }
    assert!(listed(words::SQL_KEYWORDS, "Select", true));
}

#[test]
fn c_and_what_comes_from_it() {
    assert_eq!(
        seen(
            "c",
            "#include <a.h>\nstatic int size(void) { return 0x1F; }"
        ),
        "C‹#include <a.h>› F‹static› F‹int› F‹size› F‹void› K‹return› N‹0x1F›"
    );
    assert_eq!(
        seen("cpp", "auto s = R\"x(a )\")x\"; // c\nvoid A::go() {}"),
        "K‹auto› T‹R\"x(a )\")x\"› C‹// c› F‹void› F‹A::go›"
    );
    assert_eq!(
        seen("csharp", "public int Size(string a) => $\"{a} {1}\";"),
        "K‹public› K‹int› F‹Size› K‹string› T‹$\"{a} {› N‹1› T‹}\"›"
    );
    assert_eq!(
        seen("java", "@Override public String title() { return null; }"),
        "C‹@Override› K‹public› F‹String› F‹title› K‹return› N‹null›"
    );
    assert_eq!(
        seen("go", "func (n *Note) Title() string { return `a` }"),
        "K‹func› F‹Title› F‹string› K‹return› T‹`a`›"
    );
}

#[test]
fn kotlin_rust_and_swift() {
    assert_eq!(
        seen("kotlin", "fun List<Int>.half(at: Note = 2) = \"$a ${1}\""),
        "K‹fun› K‹Int› F‹half› F‹Note› N‹2› T‹\"$a ${› N‹1› T‹}\"›"
    );
    assert_eq!(
        seen(
            "rust",
            "/* a /* b */ c */ fn go<'a>(x: &'a str) { r#\"\"\"#; 'x' }"
        ),
        "C‹/* a /* b */ c */› K‹fn› F‹go› N‹'a› N‹'a› F‹str› T‹r#\"\"\"#› T‹'x'›"
    );
    assert_eq!(
        seen("rust", "#[test] impl Note { println!(\"a\"); }"),
        "C‹#[test]› K‹impl› F‹Note› K‹println!› T‹\"a\"›"
    );
    assert_eq!(
        seen(
            "swift",
            "@objc func add(for note: Note) { \"\\(note.count + 1)\" }"
        ),
        "K‹@objc› K‹func› F‹add› F‹Note› T‹\"\\(note.count + › N‹1› T‹)\"›"
    );
}

#[test]
fn scripts_with_patterns_and_tags() {
    assert_eq!(
        seen(
            "javascript",
            "const go = async (a) => a / 2 / /[/]x/g.test(b)"
        ),
        "K‹const› F‹go› K‹async› N‹2› T‹/[/]x/g› F‹test›"
    );
    assert_eq!(
        seen("javascript", "`a ${b ? `c ${1}` : 'd'} e` + MAX"),
        "T‹`a ${b ? `c ${› N‹1› T‹}` : 'd'} e`› N‹MAX›"
    );
    assert_eq!(
        seen(
            "javascript",
            "return <a b=\"c\" d={() => 1}>it's {go(2)}</a>"
        ),
        "K‹return› F‹a› N‹b› T‹\"c\"› N‹d› N‹1› F‹go› N‹2› F‹a›"
    );
    assert_eq!(
        seen("typescript", "@Input() size?: number = <Note>value"),
        "C‹@Input› N‹size› K‹number› F‹Note›"
    );
}

#[test]
fn python_ruby_php_lua_and_sql() {
    assert_eq!(
        seen(
            "python",
            "@app.get(\"/\")\ndef go(a: int = 1): return f\"{a:>{5}} {{b}}\""
        ),
        "C‹@app.get(\"/\")› K‹def› F‹go› K‹int› N‹1› K‹return› T‹f\"{a:>{› N‹5› T‹}} {{b}}\"›"
    );
    assert_eq!(
        seen("ruby", "def self.go?(a: :b) = \"#{a}\" =~ /x/i # c"),
        "K‹def› F‹go?› N‹a:› N‹:b› T‹\"#{a}\"› T‹/x/i› C‹# c›"
    );
    assert_eq!(
        seen("php", "<?php $if = new Note(size: 1); #[Pure]"),
        "C‹<?php› K‹new› F‹Note› N‹size› N‹1› C‹#[Pure]›"
    );
    assert_eq!(
        seen("lua", "function a.b:c() --[[ d\n]] return [=[ e ]] ]=] end"),
        "K‹function› F‹a.b:c› C‹--[[ d\n]]› K‹return› T‹[=[ e ]] ]=]› K‹end›"
    );
    assert_eq!(
        seen(
            "sql",
            "Select count(*), n.date FROM n WHERE a = 'it''s' -- b"
        ),
        "K‹Select› K‹count› K‹FROM› K‹WHERE› T‹'it''s'› C‹-- b›"
    );
}

#[test]
fn shells() {
    assert_eq!(
        seen("bash", "go() { echo \"$(cat \"a\")\" a#b; } # c"),
        "F‹go› K‹echo› T‹\"$(cat \"a\")\"› C‹# c›"
    );
    assert_eq!(
        seen("bash", "cat <<EOF | sort\nif $x\nEOF\nfi"),
        "K‹cat› T‹EOF› K‹sort› T‹if $x\nEOF› K‹fi›"
    );
    assert_eq!(
        seen(
            "powershell",
            "Get-Item -Path \"a`\"b\" | where { $_ -eq [int]1 }"
        ),
        "K‹Get-Item› N‹-Path› T‹\"a`\"b\"› K‹where› K‹int› N‹1›"
    );
}

#[test]
fn styles_tell_a_selector_from_a_value() {
    assert_eq!(
        seen(
            "css",
            "a:hover, .b[c] { color: #fff !important; top: calc(1px) }"
        ),
        "K‹a› T‹[c]› N‹color› N‹#fff› C‹!important› N‹top› K‹calc› N‹1px›"
    );
    assert_eq!(
        seen("scss", "$a: 2; ul { li:hover { top: $a; } // b\n}"),
        "N‹2› K‹ul› K‹li› N‹top› C‹// b›"
    );
}

#[test]
fn markup_with_a_script_and_a_style_inside() {
    assert_eq!(
        seen(
            "xml",
            "<!-- a --><p id=\"b\">if &amp;</p><style>p{top:0}</style>"
        ),
        "C‹<!-- a -->› F‹p› N‹id› T‹\"b\"› N‹&amp;› F‹p› F‹style› K‹p› N‹top› N‹0› F‹style›"
    );
    assert_eq!(
        seen("xml", "<script>let a = '<p>'</script><br/>"),
        "F‹script› K‹let› T‹'<p>'› F‹script› F‹br›"
    );
    assert_eq!(
        seen(
            "markdown",
            "# A *b*\n*c **d*** `*e*` [f](g) snake_case_name\n> h"
        ),
        "F‹# A *b*› E‹*c › S‹**d**› E‹*› T‹f› C‹> h›"
    );
    assert_eq!(seen("markdown", "```\n# a\n```\n**b**"), "S‹**b**›");
}

#[test]
fn values_line_by_line() {
    assert_eq!(
        seen("json", "{\"a\": \"b\", // c\n\"d\": -1.5e3}"),
        "N‹\"a\"› T‹\"b\"› C‹// c› N‹\"d\"› N‹-1.5e3›"
    );
    assert_eq!(
        seen(
            "yaml",
            "a: b c # d\n- e: [1, f]\n  g: |\n    h: i\n  j: yes"
        ),
        "N‹a:› T‹b c› C‹# d› N‹e:› N‹1› T‹f› N‹g:› T‹|\n    h: i› N‹j:› N‹yes›"
    );
    assert_eq!(
        seen("ini", "[a.b] # c\nd = \"e\"\nf = [1,\n true]"),
        "F‹[a.b]› C‹# c› N‹d› T‹\"e\"› N‹f› N‹1› N‹true›"
    );
    assert_eq!(
        seen("diff", "@@ -1 +1 @@ fn a\n-b\n+c\n d"),
        "C‹@@ -1 +1 @@› D‹-b› T‹+c›"
    );
    assert_eq!(
        seen("dockerfile", "FROM rust:1.9\nRUN cd a \\\n  && echo b"),
        "K‹FROM› N‹1.9› K‹RUN› K‹cd› K‹echo›"
    );
}

#[test]
fn a_text_not_closed_yet_ends_with_its_line() {
    for id in [
        "c",
        "go",
        "java",
        "javascript",
        "json",
        "kotlin",
        "python",
        "swift",
    ] {
        assert_eq!(seen(id, "\"a\n2"), "T‹\"a› N‹2›", "{id}");
    }
    assert_eq!(seen("javascript", "/* a\nb"), "C‹/* a\nb›");
}

/// What is typed is seldom right, so every start of a code and some of its
/// pieces put together in the wrong order are read too.
#[test]
fn any_code_is_read_to_its_end_in_every_language() {
    let codes = [
        "é\"${a}\" 'b\\' `c` /* d */ // e\n#[f] <g h=\"i\">{j}</g> <<K\nl\nK",
        "r#\"a\"# @b(c) $\"{d}\" \"\"\"e\"\"\" f'{g}' %w[h] :i ?j\\ [k](l) **m** 1.5e+3",
        "= /[/ <<~A\n🦊\u{0}\\\n{{ x }} |\n  y: &z !w\n--[==[ --[[ `${`${`${`${`${`${`${`${`${`${",
    ];
    for (_, id) in LANGUAGES {
        for code in codes {
            for (at, _) in code.char_indices() {
                for text in [
                    &code[..at],
                    &code[at..],
                    &[&code[at..], &code[..at]].concat(),
                ] {
                    let mut last = 0;
                    for (range, _) in colours(id, text) {
                        assert!(
                            last <= range.start && range.start < range.end,
                            "{id} {text}"
                        );
                        assert!(text.get(range.clone()).is_some(), "{id} {text}");
                        last = range.end;
                    }
                }
            }
        }
    }
}
