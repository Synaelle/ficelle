// SPDX-License-Identifier: AGPL-3.0-or-later

//! Getting the files of a font, each checked before anything reads it.

use std::io::Read;
use std::path::Path;
use std::time::Duration;

use super::Pack;
use crate::session::Failure;

/// The Fontsource release asked for, the one the project's host mirrors.
const FONTSOURCE: &str = "5.3.0";
/// A file is tens of kilobytes, this is far above any.
const MOST: u64 = 4 * 1024 * 1024;
const TRIES: usize = 3;
const BETWEEN_TRIES: Duration = Duration::from_millis(300);
const LONGEST: Duration = Duration::from_secs(30);

/// The SHA-256 of each file of the release above, as both hosts serve them.
/// Anything else, from either, is refused: the system's font engine reads
/// these files, so only the ones checked here may reach it.
const HASHES: [(&str, &str, &str); 20] = [
    (
        "opendyslexic",
        "latin-400-normal",
        "f007004af3cda5d8076e57c943f8cc8d00a0da25988b1ae1048683d60e7cac1a",
    ),
    (
        "opendyslexic",
        "latin-700-normal",
        "dd9fa9c7991113b0dddefe9506a30ad26b48e302b7a8fb91719a4726e8fde85b",
    ),
    (
        "opendyslexic",
        "latin-400-italic",
        "eb6a1bacf7e7c87a08116af4cd00a82064fbe61647b9a0d4d70a339890268f88",
    ),
    (
        "opendyslexic",
        "latin-700-italic",
        "a20d82c2a1a0a6ab74796529aca31bfbae93e3e58f5a7360cba854dd98a15214",
    ),
    (
        "ubuntu",
        "latin-400-normal",
        "dabae363ac0ae6c3b2a137a32f7132b42520a8af252f87aa6c2198f2a79cf91c",
    ),
    (
        "ubuntu",
        "latin-700-normal",
        "3658a0717e347c1db8d80dd565584b9dc56769fbf87909c50a4a7740206ec5f7",
    ),
    (
        "ubuntu",
        "latin-400-italic",
        "bc79d1b312559bbb2fec09c60895b411a60403586df8907fc022afaae3be7971",
    ),
    (
        "ubuntu",
        "latin-700-italic",
        "c43326719ec42ca99c5f6ee1c6107ebe59f636812c4a0e93a58a2e7051db4930",
    ),
    (
        "ubuntu",
        "latin-ext-400-normal",
        "7db064fa5c5d305d684608744d621aa724ec4f1c6b00bb647697f4d8d3e78df1",
    ),
    (
        "ubuntu",
        "latin-ext-700-normal",
        "30073583012b73a5c05c290e601325850ddbc7c7a1241561ec9264b8744c2a86",
    ),
    (
        "ubuntu",
        "latin-ext-400-italic",
        "b923867df5e5862a03c79e4d38ad76d5102da1a5a01d8ccadc75c05e0786e8bd",
    ),
    (
        "ubuntu",
        "latin-ext-700-italic",
        "794cd2c5767e39c9273da3a321c0f65a599d6c5a08d24a6c7c3798bea6de00d7",
    ),
    (
        "jetbrains-mono",
        "latin-400-normal",
        "14425ba9c695763c1547f48a206b7aa60350a33ae23de09f0407877f3fcd89eb",
    ),
    (
        "jetbrains-mono",
        "latin-700-normal",
        "d0d4e818808f2a0ba39b2b09d1989366f63494e295f003c7ef436697378507e8",
    ),
    (
        "jetbrains-mono",
        "latin-400-italic",
        "87ddac4a62229787528cf4ac3fa58137b62a9aec364c44fc0f40470bcda9efba",
    ),
    (
        "jetbrains-mono",
        "latin-700-italic",
        "2cd42fe8f872ef7e06156fe04338b23fc4ec532e66450c8e931db43473c0306c",
    ),
    (
        "jetbrains-mono",
        "latin-ext-400-normal",
        "505dfba8ecbe77e82765f36d317ed7ef4ac42719dc5f4ae68d1c483fd22d0d14",
    ),
    (
        "jetbrains-mono",
        "latin-ext-700-normal",
        "45a606d88f72bc0afae4d1a6988e3dba3a5e77ee51aa3b550e37c31c728f4d2d",
    ),
    (
        "jetbrains-mono",
        "latin-ext-400-italic",
        "a53b6b29b1621cdf51140761869e160521fc566a4a9f312d9b92e7178d433bc7",
    ),
    (
        "jetbrains-mono",
        "latin-ext-700-italic",
        "ebfe512fe16186a55f5576fec93d877718e25f90be5ad12223ea624498c33b1e",
    ),
];

/// Whether it is the file known for this font and name.
fn known(id: &str, name: &str, bytes: &[u8]) -> bool {
    HASHES
        .iter()
        .any(|&(i, n, hash)| i == id && n == name && app_core::blobs::sha256_hex(bytes) == hash)
}

/// The files of `pack` that could be had, by name. Those not in `dir` are
/// downloaded. The font fails without its first.
pub fn files(pack: Pack, dir: &Path) -> Result<Vec<(&'static str, Vec<u8>)>, Failure> {
    std::fs::create_dir_all(dir)?;
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(LONGEST))
        // the name alone: an outside host has no need of the version
        .user_agent(app_brand::SLUG)
        .build()
        .into();
    let hosts = [
        format!("{}/{}", app_brand::FONTS_URL, pack.id),
        format!("{}/{}@{FONTSOURCE}", app_brand::FONTS_SOURCE_URL, pack.id),
    ];
    let mut have = Vec::new();
    for name in pack.files {
        let path = dir.join(format!("{name}.woff2"));
        if let Ok(bytes) = std::fs::read(&path)
            && known(pack.id, name, &bytes)
        {
            have.push((*name, bytes));
            continue;
        }
        let bytes = match fetched(&agent, &hosts, pack.id, name) {
            Ok(bytes) => bytes,
            // the first is needed, the others can wait for another start
            Err(failure) if have.is_empty() => return Err(failure),
            Err(_) => continue,
        };
        // written whole or not at all, over one that was not the known one
        let part = dir.join(format!("{name}.part"));
        std::fs::write(&part, &bytes)?;
        std::fs::rename(&part, &path)?;
        have.push((*name, bytes));
    }
    Ok(have)
}

/// The file `name` from the first host that has the known one.
fn fetched(
    agent: &ureq::Agent,
    hosts: &[String],
    id: &str,
    name: &str,
) -> Result<Vec<u8>, Failure> {
    let mut last = String::new();
    for host in hosts {
        match fetch(agent, &format!("{host}/{name}.woff2")) {
            Ok(bytes) if known(id, name, &bytes) => return Ok(bytes),
            Ok(_) => "another file came than the known one".clone_into(&mut last),
            Err(err) => last = err,
        }
    }
    Err(Failure::new("offline", last))
}

/// One file. The files are small and a connection may hiccup: a failure on
/// the way is tried again.
fn fetch(agent: &ureq::Agent, url: &str) -> Result<Vec<u8>, String> {
    let mut last = String::new();
    for turn in 0..TRIES {
        if turn > 0 {
            std::thread::sleep(BETWEEN_TRIES);
        }
        match agent.get(url).call() {
            Ok(response) => {
                let mut bytes = Vec::new();
                let mut body = response.into_body().into_reader().take(MOST);
                match body.read_to_end(&mut bytes) {
                    Ok(_) => return Ok(bytes),
                    Err(err) => last = err.to_string(),
                }
            }
            Err(err @ ureq::Error::StatusCode(404)) => return Err(err.to_string()),
            Err(err) => last = err.to_string(),
        }
    }
    Err(last)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fonts::{DYSLEXIC, FILES, JETBRAINS, UBUNTU};

    #[test]
    fn every_file_asked_for_has_a_hash_and_nothing_else_is_taken() {
        for pack in [UBUNTU, JETBRAINS, DYSLEXIC] {
            for name in pack.files {
                let own = |(id, file, _): &&(&str, &str, &str)| *id == pack.id && file == name;
                assert_eq!(HASHES.iter().filter(own).count(), 1, "{} {name}", pack.id);
            }
        }
        assert!(HASHES.iter().all(|(_, name, _)| FILES.contains(name)));
        assert!(!known("ubuntu", "latin-400-normal", b"wOF2 anything"));
    }

    /// Answers each request with `body`, and says how many came.
    fn host(body: &'static [u8]) -> (String, std::sync::mpsc::Receiver<()>) {
        use std::io::{BufRead, BufReader, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        let (asked, count) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                let mut lines = BufReader::new(stream.try_clone().unwrap()).lines();
                while lines.next().is_some_and(|line| !line.unwrap().is_empty()) {}
                let head = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                stream.write_all(head.as_bytes()).unwrap();
                stream.write_all(body).unwrap();
                if asked.send(()).is_err() {
                    return;
                }
            }
        });
        (address, count)
    }

    #[test]
    fn another_file_than_the_known_one_is_refused_from_every_host() {
        let (first, asked_first) = host(b"wOF2 anything");
        let (second, asked_second) = host(b"");
        let agent = ureq::Agent::new_with_defaults();
        let failure = fetched(&agent, &[first, second], "ubuntu", "latin-400-normal");
        assert_eq!(failure.unwrap_err().kind, "offline");
        assert!(asked_first.recv().is_ok() && asked_second.recv().is_ok());
    }
}
