// SPDX-License-Identifier: AGPL-3.0-or-later

//! The fonts the app does not carry, to stay small: Ubuntu, JetBrains Mono
//! and OpenDyslexic. Each is downloaded once, when it is picked, and kept
//! beside the notes. It comes from the project's own host, and from
//! Fontsource on jsDelivr only when that fails. Until it is here, and when it
//! cannot be had, the default font stays.

mod download;
mod sfnt;

use std::borrow::Cow;
use std::collections::HashMap;

use gpui_kit::{App, BorrowAppContext, FontFallbacks, Global, SharedString};

use crate::look;
use crate::session::{Failure, data_dir};
use crate::settings::{CodeFont, Font, Prefs, prefs};

/// OpenDyslexic for code, so that its columns stay in line. Made for the app
/// and small, it comes with it.
const DYSLEXIC_MONO: &[u8] =
    include_bytes!("../../client/src/styles/opendyslexic/opendyslexic-mono-400-normal.woff2");

/// A font and its files.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pack {
    /// Fontsource's name for it, and its folder's.
    id: &'static str,
    /// Its name, for the person and for the window.
    pub family: &'static str,
    /// The first is needed, the others are used when they come.
    files: &'static [&'static str],
}

/// Latin and its extension, regular, bold and their italics.
const FILES: &[&str] = &[
    "latin-400-normal",
    "latin-700-normal",
    "latin-400-italic",
    "latin-700-italic",
    "latin-ext-400-normal",
    "latin-ext-700-normal",
    "latin-ext-400-italic",
    "latin-ext-700-italic",
];

const UBUNTU: Pack = Pack {
    id: "ubuntu",
    family: "Ubuntu",
    files: FILES,
};
const JETBRAINS: Pack = Pack {
    id: "jetbrains-mono",
    family: "JetBrains Mono",
    files: FILES,
};
const DYSLEXIC: Pack = Pack {
    id: "opendyslexic",
    family: "OpenDyslexic",
    // it has no extension
    files: FILES.split_at(4).0,
};

/// Where a font that is picked stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Standing {
    Loading,
    Failed(Failure),
    Here,
}

#[derive(Default)]
struct Fonts(HashMap<&'static str, Standing>);

impl Global for Fonts {}

/// The fonts the settings ask for beside those of the app.
fn asked(prefs: &Prefs) -> Vec<Pack> {
    let text = (prefs.font == Font::Ubuntu).then_some(UBUNTU);
    let code = (prefs.code_font == CodeFont::JetbrainsMono).then_some(JETBRAINS);
    let dyslexic = prefs.dyslexic_font.then_some(DYSLEXIC);
    [text, code, dyslexic].into_iter().flatten().collect()
}

/// The font picked for the words, for code and for reading, and where it
/// stands. `None` for one of the app's.
pub fn picked(prefs: &Prefs) -> [Option<Pack>; 3] {
    let own = asked(prefs);
    [UBUNTU, JETBRAINS, DYSLEXIC].map(|pack| own.contains(&pack).then_some(pack))
}

pub fn standing(pack: Pack, cx: &App) -> Option<Standing> {
    cx.try_global::<Fonts>()?.0.get(pack.id).cloned()
}

/// Gets the fonts the settings ask for that are not here yet. At the start
/// and after each change of them.
pub fn follow(cx: &mut App) {
    let own = asked(prefs(cx));
    let fonts = cx.default_global::<Fonts>();
    // one that failed is tried again once it is picked again
    fonts.0.retain(|id, standing| {
        !matches!(standing, Standing::Failed(_)) || own.iter().any(|pack| pack.id == *id)
    });
    let missing: Vec<_> = own
        .into_iter()
        .filter(|pack| !fonts.0.contains_key(pack.id))
        .collect();
    for pack in missing {
        get(pack, cx);
    }
}

/// Tries again to get a font that did not come.
pub fn again(pack: Pack, cx: &mut App) {
    get(pack, cx);
    cx.refresh_windows();
}

fn get(pack: Pack, cx: &mut App) {
    set(pack, Standing::Loading, cx);
    let reading = cx.background_executor().spawn(async move { read(pack) });
    cx.spawn(async move |cx| {
        let read = reading.await;
        cx.update(|cx| {
            let added = read.and_then(|fonts| {
                let fonts = fonts.into_iter().map(Cow::Owned).collect();
                let added = cx.text_system().add_fonts(fonts);
                added.map_err(|err| Failure::new("file", format!("{err:#}")))
            });
            let standing = match added {
                Ok(()) => Standing::Here,
                Err(failure) => {
                    eprintln!("{} did not come: {}", pack.family, failure.detail);
                    Standing::Failed(failure)
                }
            };
            set(pack, standing, cx);
            look::apply(cx);
        });
    })
    .detach();
}

fn set(pack: Pack, standing: Standing, cx: &mut App) {
    cx.default_global::<Fonts>();
    cx.update_global(|fonts: &mut Fonts, _| fonts.0.insert(pack.id, standing));
}

/// The files of a font as the window reads them, downloaded when they are
/// not on this device.
fn read(pack: Pack) -> Result<Vec<Vec<u8>>, Failure> {
    let data = data_dir().ok_or_else(|| Failure::new("file", "no folder for the app"))?;
    let dir = data.join("vault").join("fonts").join(pack.id);
    let mut fonts = Vec::new();
    for (name, bytes) in download::files(pack, &dir)? {
        // the letters of the extension are a font of their own: two of one
        // name would be taken one for the other
        let family = if name.contains("-ext-") {
            further(pack.family)
        } else {
            pack.family.to_owned()
        };
        let bold = name.contains("-700-");
        let italic = name.ends_with("-italic");
        fonts.push(sfnt::read(&bytes, &family, bold, italic)?);
    }
    if pack == DYSLEXIC {
        fonts.push(sfnt::read(DYSLEXIC_MONO, &mono(), false, false)?);
    }
    Ok(fonts)
}

/// The name of the letters past the usual ones.
fn further(family: &str) -> String {
    format!("{family} Ext")
}

fn mono() -> String {
    format!("{} Mono", DYSLEXIC.family)
}

/// The fonts everything is drawn with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Families {
    /// The interface's.
    pub ui: SharedString,
    /// The words of a note.
    pub words: SharedString,
    pub code: SharedString,
}

/// `own` with the fonts picked in the settings, once they are here.
pub fn dressed(own: Families, prefs: &Prefs, cx: &App) -> Families {
    let here = |pack: Pack| standing(pack, cx) == Some(Standing::Here);
    let [text, code, dyslexic] = picked(prefs).map(|pack| pack.filter(|pack| here(*pack)));
    if let Some(dyslexic) = dyslexic {
        return Families {
            ui: dyslexic.family.into(),
            words: dyslexic.family.into(),
            code: mono().into(),
        };
    }
    let mut families = own;
    if let Some(text) = text {
        families.ui = text.family.into();
        families.words = text.family.into();
    }
    if let Some(code) = code {
        families.code = code.family.into();
    }
    families
}

/// Where the letters are that a downloaded font has in other files.
pub fn fallbacks(families: &Families) -> Option<FontFallbacks> {
    let ext = [&families.words, &families.code]
        .into_iter()
        .filter(|family| [UBUNTU.family, JETBRAINS.family].contains(&&***family))
        .map(|family| further(family))
        .collect::<Vec<_>>();
    (!ext.is_empty()).then(|| FontFallbacks::from_fonts(ext))
}
