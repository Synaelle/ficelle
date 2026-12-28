// SPDX-License-Identifier: AGPL-3.0-or-later

//! The addresses of links: what is typed for one, and which can be followed.

/// What a link may lead to. Files of this device and scripts are not for a
/// note to open.
const SCHEMES: [&str; 10] = [
    "http", "https", "ftp", "ftps", "mailto", "tel", "callto", "sms", "cid", "xmpp",
];

/// The scheme of an address, when it has one: `example.org:80` has none.
fn scheme(address: &str) -> Option<&str> {
    let (scheme, rest) = address.split_once(':')?;
    let named = scheme.starts_with(|letter: char| letter.is_ascii_alphabetic())
        && scheme
            .chars()
            .all(|letter| letter.is_ascii_alphanumeric() || "+.-".contains(letter));
    let port = rest.starts_with(|digit: char| digit.is_ascii_digit()) && scheme != "tel";
    (named && !port).then_some(scheme)
}

/// Whether `address` is for the browser or for mail.
pub fn on_the_web(address: &str) -> bool {
    scheme(address).is_some_and(|own| {
        ["http", "https", "mailto"]
            .iter()
            .any(|known| own.eq_ignore_ascii_case(known))
    })
}

/// Whether a link can lead to `address`.
pub fn allowed(address: &str) -> bool {
    scheme(address).is_none_or(|own| SCHEMES.iter().any(|known| own.eq_ignore_ascii_case(known)))
}

/// What was typed as an address, whole: `example.org/hours` would be a path
/// inside the notes, which leads nowhere.
pub fn whole(typed: &str) -> String {
    let typed = typed.trim();
    if scheme(typed).is_some() || typed.starts_with(['/', '#', '.', '?']) {
        return typed.to_owned();
    }
    if typed.contains('@') && !typed.contains('/') {
        return format!("mailto:{typed}");
    }
    let host = typed.split(['/', '?', '#']).next().unwrap_or("");
    let (host, port) = host.split_once(':').unwrap_or((host, "80"));
    let parts: Vec<_> = host.split('.').collect();
    let word = |part: &&str| {
        !part.is_empty()
            && part
                .chars()
                .all(|letter| letter.is_alphanumeric() || "-_".contains(letter))
    };
    let domain = parts.len() > 1
        && parts.iter().all(word)
        && !port.is_empty()
        && port.chars().all(|digit| digit.is_ascii_digit());
    if domain {
        format!("https://{typed}")
    } else {
        typed.to_owned()
    }
}

/// The anchor GitHub gives a heading: lower case, no punctuation, a dash for
/// each space.
pub fn slug(heading: &str) -> String {
    heading
        .trim()
        .to_lowercase()
        .chars()
        .filter_map(|letter| match letter {
            letter if letter.is_whitespace() => Some('-'),
            letter if letter.is_alphanumeric() || letter == '_' || letter == '-' => Some(letter),
            _ => None,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bare_domain_gets_its_scheme() {
        for (typed, wanted) in [
            (" example.org/hours ", "https://example.org/hours"),
            ("example.org:8080", "https://example.org:8080"),
            ("me@example.org", "mailto:me@example.org"),
            ("http://a.b", "http://a.b"),
            ("#seeds", "#seeds"),
            ("notes", "notes"),
            ("tel:123", "tel:123"),
            ("", ""),
        ] {
            assert_eq!(whole(typed), wanted, "{typed}");
        }
    }

    #[test]
    fn a_link_leads_to_no_file_and_no_script() {
        for address in [
            "https://a.b",
            "attachments/a.png",
            "#a",
            "tel:12",
            "",
            "MAILTO:a@b",
        ] {
            assert!(allowed(address), "{address}");
        }
        for address in [
            "file:///etc/passwd",
            "javascript:alert(1)",
            "C:\\a",
            "data:text/html,a",
        ] {
            assert!(!allowed(address), "{address}");
        }
        assert!(on_the_web("HTTPS://a.b") && !on_the_web("ftp://a.b") && !on_the_web("a.b"));
    }

    #[test]
    fn a_heading_has_the_anchor_github_gives_it() {
        assert_eq!(slug(" What's new, in 2.0? "), "whats-new-in-20");
        assert_eq!(slug("Été à Nîmes"), "été-à-nîmes");
    }
}
