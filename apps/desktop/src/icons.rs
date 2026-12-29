// SPDX-License-Identifier: AGPL-3.0-or-later

//! The icons, Lucide's, from the files the other interfaces use.

use std::borrow::Cow;
use std::f32::consts::PI;

use gpui_kit::{
    AssetSource, ElementId, Hsla, IntoElement, Rems, RenderOnce, SharedString, Svg, Transformation,
    Window, prelude::*, radians, svg,
};

use crate::motion;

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
    Maximize = "square",
    Minimize = "minus",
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
    Window = "app-window",
}

/// Gives the ready-made controls the icons they draw.
pub struct Icons;

impl AssetSource for Icons {
    fn load(&self, path: &str) -> gpui_kit::Result<Option<Cow<'static, [u8]>>> {
        let name = path
            .strip_prefix("icons/")
            .and_then(|path| path.strip_suffix(".svg"));
        // those that have another name there
        let name = match name {
            Some("close" | "window-close") => Some("x"),
            Some("delete") => Some("trash-2"),
            Some("window-maximize") => Some("square"),
            Some("window-minimize") => Some("minus"),
            Some("window-restore") => Some("copy"),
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
    /// The name of an arrow that turns down, and whether it is.
    turned: Option<(ElementId, bool)>,
}

pub fn icon(icon: Icon, size: Rems) -> Drawn {
    Drawn {
        icon,
        size,
        turned: None,
    }
}

impl Drawn {
    /// The arrow of something that folds: it points down when that is open,
    /// and turns there.
    pub fn turned(mut self, id: impl Into<ElementId>, open: bool) -> Self {
        self.turned = Some((id.into(), open));
        self
    }

    /// The picture itself, for what moves it.
    pub fn svg(self, color: Hsla) -> Svg {
        svg()
            .data(self.icon.data())
            .size(self.size)
            .flex_none()
            .text_color(color)
    }
}

impl RenderOnce for Drawn {
    fn render(mut self, window: &mut Window, cx: &mut gpui_kit::App) -> impl IntoElement {
        let up = self.icon == Icon::Up;
        let color = window.text_style().color;
        if let Some((id, open)) = self.turned.take() {
            return motion::turned(self.svg(color), id, open, window, cx);
        }
        self.svg(color).when(up, |this| {
            this.with_transformation(Transformation::rotate(radians(PI)))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_title_bar_has_its_icons() {
        for name in ["close", "maximize", "minimize", "restore"] {
            let path = format!("icons/window-{name}.svg");
            assert!(Icons.load(&path).unwrap().is_some(), "{name}");
        }
    }
}
