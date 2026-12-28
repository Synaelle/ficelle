// SPDX-License-Identifier: AGPL-3.0-or-later

//! The icons, Lucide's, from the files the other interfaces use.

use std::borrow::Cow;
use std::f32::consts::PI;

use gpui_kit::{
    AssetSource, IntoElement, Rems, RenderOnce, SharedString, Transformation, Window, prelude::*,
    radians, svg,
};

macro_rules! icons {
    ($($name:ident = $file:literal,)*) => {
        /// An icon, named for what it says.
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub enum Icon {
            $($name,)*
        }

        impl Icon {
            pub fn data(self) -> &'static [u8] {
                match self {
                    $(Self::$name => include_bytes!(concat!(
                        "../../client/src/lib/icons/lucide/", $file, ".svg"
                    )),)*
                }
            }
        }

        /// The files by name.
        const FILES: &[(&str, Icon)] = &[$(($file, Icon::$name),)*];
    };
}

icons! {
    Again = "refresh-cw",
    AllNotes = "files",
    Attachment = "paperclip",
    Back = "chevron-left",
    Bold = "bold",
    Bullets = "list",
    Check = "check",
    Close = "x",
    Code = "code",
    Conflict = "cloud-alert",
    Copy = "copy",
    Database = "database",
    Down = "chevron-down",
    Erase = "delete",
    Export = "download",
    Eye = "eye",
    EyeOff = "eye-off",
    Fingerprint = "fingerprint",
    Folder = "folder",
    FolderOpen = "folder-open",
    Heading = "heading",
    History = "history",
    Image = "image",
    Info = "info",
    InlineCode = "braces",
    Italic = "italic",
    Key = "key-round",
    Keyboard = "keyboard",
    Languages = "languages",
    Link = "link",
    Lock = "lock",
    Markdown = "file-text",
    More = "ellipsis",
    Move = "folder-input",
    NewNote = "square-pen",
    NoFolder = "inbox",
    Numbers = "list-ordered",
    Offline = "cloud-off",
    OpenFile = "external-link",
    Palette = "palette",
    Pencil = "pencil-line",
    Pin = "pin",
    Plus = "plus",
    Quote = "quote",
    Restore = "undo-2",
    Right = "chevron-right",
    Search = "search",
    Settings = "settings",
    Sides = "panel-left",
    Strike = "strikethrough",
    Synced = "cloud-check",
    Syncing = "refresh-cw",
    Table = "table",
    Tasks = "list-checks",
    Trash = "trash-2",
    Type = "type",
    Up = "chevron-down",
    Warning = "triangle-alert",
}

/// Gives the ready-made controls the icons they draw.
pub struct Icons;

impl AssetSource for Icons {
    fn load(&self, path: &str) -> gpui_kit::Result<Option<Cow<'static, [u8]>>> {
        let name = path
            .strip_prefix("icons/")
            .and_then(|path| path.strip_suffix(".svg"));
        // two that have another name there
        let name = match name {
            Some("close") => Some("x"),
            Some("delete") => Some("trash-2"),
            name => name,
        };
        let icon = FILES.iter().find(|(file, _)| Some(*file) == name);
        Ok(icon.map(|(_, icon)| Cow::Borrowed(icon.data())))
    }

    fn list(&self, _: &str) -> gpui_kit::Result<Vec<SharedString>> {
        Ok(Vec::new())
    }
}

/// An icon in the colour of the text around it.
#[derive(IntoElement)]
pub struct Drawn {
    icon: Icon,
    size: Rems,
}

pub fn icon(icon: Icon, size: Rems) -> Drawn {
    Drawn { icon, size }
}

impl RenderOnce for Drawn {
    fn render(self, window: &mut Window, _: &mut gpui_kit::App) -> impl IntoElement {
        svg()
            .data(self.icon.data())
            .size(self.size)
            .flex_none()
            .when(self.icon == Icon::Up, |this| {
                this.with_transformation(Transformation::rotate(radians(PI)))
            })
            .text_color(window.text_style().color)
    }
}
