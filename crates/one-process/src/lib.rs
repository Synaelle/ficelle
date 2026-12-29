// SPDX-License-Identifier: AGPL-3.0-or-later

//! One process for the desktop app. The first start holds a name of the
//! system. A second one hands it what it was started with and ends.
//!
//! The names and what is sent are those of the app before this one, so that a
//! start during an update meets whichever of the two is running.

use std::path::PathBuf;

#[cfg(target_os = "linux")]
#[path = "linux.rs"]
mod system;
#[cfg(windows)]
#[path = "windows.rs"]
mod system;

/// What the app was started with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Start {
    /// The program itself comes first.
    pub args: Vec<String>,
    /// The folder that relative names are in.
    pub folder: PathBuf,
}

impl Start {
    /// This process's own.
    pub fn own() -> Self {
        Self {
            args: std::env::args_os()
                .map(|arg| arg.to_string_lossy().into_owned())
                .collect(),
            folder: std::env::current_dir().unwrap_or_default(),
        }
    }
}

/// Whether this is the first start.
pub enum Claim {
    /// It is, as long as this is kept.
    First(Held),
    /// Another one runs, and has what this one was started with.
    Second,
    /// The system cannot say, or the other one does not answer.
    Unknown,
}

/// The name, let go of when this is dropped.
pub struct Held(#[expect(dead_code, reason = "held until it is dropped")] system::Held);

/// Takes the name `id`, or hands `own` to the process that has it. `heard`
/// gets what later starts hand over, on a thread of its own.
pub fn claim(id: &str, own: &Start, heard: impl Fn(Start) + Send + Sync + 'static) -> Claim {
    system::claim(id, own, Box::new(heard))
}

type Heard = Box<dyn Fn(Start) + Send + Sync>;

#[cfg(all(test, any(windows, target_os = "linux")))]
mod tests {
    use std::sync::mpsc;
    use std::time::Duration;

    use super::*;

    #[test]
    fn a_second_start_hands_over_its_files_and_its_folder() {
        let id = format!("com.synaelle.ficelle.test.p{}", std::process::id());
        let (tell, told) = mpsc::channel();
        let first = claim(&id, &Start::own(), move |start| {
            let _ = tell.send(start);
        });
        let Claim::First(held) = first else {
            // a build machine with no session bus has nothing to claim
            assert!(cfg!(target_os = "linux") && matches!(first, Claim::Unknown));
            return;
        };
        let start = Start {
            args: vec![
                "ficelle".into(),
                "été | notes.md".into(),
                String::new(),
                "b.txt".into(),
            ],
            folder: std::env::temp_dir(),
        };
        assert!(matches!(claim(&id, &start, |_| {}), Claim::Second));
        let got = told.recv_timeout(Duration::from_secs(5));
        assert_eq!(got.ok(), Some(start.clone()));
        // once it is let go of, the next one is the first
        drop(held);
        assert!(matches!(claim(&id, &start, |_| {}), Claim::First(_)));
    }
}
