// SPDX-License-Identifier: AGPL-3.0-or-later

//! Linux: the name is one of the session bus, and what has it takes calls.

use std::path::PathBuf;

use zbus::blocking::Connection;
use zbus::blocking::connection::Builder;
use zbus::interface;

use super::{Claim, Heard, Start};

const CALLED: &str = "org.SingleInstance.DBus";

/// The name goes with the connection.
pub struct Held {
    _connection: Connection,
}

struct Ear(Heard);

#[interface(name = "org.SingleInstance.DBus")]
impl Ear {
    fn execute_callback(&self, args: Vec<String>, folder: String) {
        (self.0)(Start {
            args,
            folder: PathBuf::from(folder),
        });
    }
}

pub fn claim(id: &str, own: &Start, heard: Heard) -> Claim {
    let name = format!("{id}.SingleInstance");
    let path = format!("/{}", name.replace('.', "/").replace('-', "_"));
    match take(&name, &path, heard) {
        Ok(connection) => Claim::First(super::Held(Held {
            _connection: connection,
        })),
        Err(zbus::Error::NameTaken) => {
            if hand_over(&name, &path, own).is_ok() {
                Claim::Second
            } else {
                Claim::Unknown
            }
        }
        // with no session bus there is nobody to ask
        Err(_) => Claim::Unknown,
    }
}

fn take(name: &str, path: &str, heard: Heard) -> zbus::Result<Connection> {
    Builder::session()?
        .name(name)?
        .replace_existing_names(false)
        .allow_name_replacements(false)
        .serve_at(path, Ear(heard))?
        .build()
}

fn hand_over(name: &str, path: &str, own: &Start) -> zbus::Result<()> {
    let folder = own.folder.to_string_lossy();
    Connection::session()?.call_method(
        Some(name),
        path,
        Some(CALLED),
        "ExecuteCallback",
        &(&own.args, &*folder),
    )?;
    Ok(())
}
