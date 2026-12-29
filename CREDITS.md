# Credits

## Maker

[Synaelle](https://github.com/Synaelle) makes Ficelle.

## Contributors

No one else has contributed code yet. Contributions are welcome, and every contributor is credited here.

## Built on

Ficelle stands on the work of the projects below, with thanks. Each is listed with what Ficelle uses it for and the license it is under. The same list is in the app, in Settings, About, Credits.

### App and editor

- [Tauri](https://tauri.app/), the app on desktop and phone. Apache-2.0 or MIT.
- [Tauri plugins](https://github.com/tauri-apps/plugins-workspace), clipboard, dialogs, files, notifications, shortcuts, vibration and fingerprint. Apache-2.0 or MIT.
- [Svelte](https://svelte.dev/), the interface. MIT.
- [Tiptap](https://tiptap.dev/), the note editor. MIT.
- [ProseMirror](https://prosemirror.net/), the editing engine under Tiptap. MIT.
- [marked](https://marked.js.org/), reading Markdown. MIT.
- [highlight.js](https://highlightjs.org/), colors in code blocks. BSD-3-Clause.
- [lowlight](https://github.com/wooorm/lowlight), code blocks in the editor. MIT.
- [modern-screenshot](https://github.com/qq15725/modern-screenshot), the picture in an error report. MIT.
- [windows](https://github.com/microsoft/windows-rs), Windows system features. MIT or Apache-2.0.
- [winsafe](https://github.com/rodrigocfd/winsafe), Windows system features. MIT.
- [serde and serde_json](https://serde.rs/), reading and writing data. MIT or Apache-2.0.
- [thiserror](https://github.com/dtolnay/thiserror), error types. MIT or Apache-2.0.
- [uuid](https://github.com/uuid-rs/uuid), note and folder ids. Apache-2.0 or MIT.
- [GPUI](https://github.com/zed-industries/gpui), the new desktop app's window and drawing. Apache-2.0.
- [GPUI Kit](https://github.com/longbridge/gpui-kit), buttons, menus and other controls in the new desktop app. Apache-2.0.
- [pulldown-cmark](https://github.com/pulldown-cmark/pulldown-cmark), reading Markdown in the new desktop app. MIT.
- [arboard](https://github.com/1Password/arboard), reading formatted text from the clipboard. MIT or Apache-2.0.
- [unicode-segmentation](https://github.com/unicode-rs/unicode-segmentation), finding letters and words in text. MIT or Apache-2.0.
- [image](https://github.com/image-rs/image), opening and shrinking pictures. MIT or Apache-2.0.
- [html5ever](https://github.com/servo/html5ever), reading web pages that are pasted or imported. MIT or Apache-2.0.
- [roxmltree](https://github.com/RazrFalcon/roxmltree), reading XML exports. MIT or Apache-2.0.
- [regex](https://github.com/rust-lang/regex), finding patterns in text. MIT or Apache-2.0.
- [encoding_rs](https://github.com/hsivonen/encoding_rs), reading older text encodings. Apache-2.0 or MIT, and BSD-3-Clause.
- [md5](https://github.com/stainless-steel/md5), matching files in Evernote exports. Apache-2.0 or MIT.
- [spellbook](https://github.com/helix-editor/spellbook), checking spelling on Linux. MPL-2.0.
- [woff2-rs](https://github.com/zimond/woff2-rs), unpacking downloaded fonts. Apache-2.0.
- [sys-locale](https://github.com/1Password/sys-locale), the system's language. MIT or Apache-2.0.
- [dirs](https://codeberg.org/dirs/dirs-rs), finding the documents folder. MIT or Apache-2.0.
- [global-hotkey](https://github.com/tauri-apps/global-hotkey), the quick note shortcut. Apache-2.0 or MIT.
- [ashpd](https://github.com/bilelmoussaoui/ashpd), the quick note shortcut on Wayland. MIT.
- [x11rb](https://github.com/psychon/x11rb), keeping the quick note on top on X11. MIT or Apache-2.0.
- [smol crates](https://github.com/smol-rs), passing work between threads. Apache-2.0 or MIT.

### Storage and sync

- [Loro](https://loro.dev/), merging edits made on several devices. MIT.
- [rusqlite](https://github.com/rusqlite/rusqlite), the database from Rust. MIT.
- [SQLCipher](https://www.zetetic.net/sqlcipher/), the encrypted database. BSD-style.
- [SQLite](https://sqlite.org/), the database engine. Public domain.
- [ureq](https://github.com/algesten/ureq), talking to the sync server, fetching fonts and checking for updates. MIT or Apache-2.0.
- [tungstenite](https://github.com/snapview/tungstenite-rs), live sync connections. MIT or Apache-2.0.
- [flate2](https://github.com/rust-lang/flate2-rs), compression. MIT or Apache-2.0.
- [tar](https://github.com/composefs/tar-rs), backup archives. MIT or Apache-2.0.
- [zip](https://github.com/zip-rs/zip2), ZIP exports and imports. MIT.
- [jiff](https://github.com/BurntSushi/jiff), dates and times. Unlicense or MIT.
- [tempfile](https://github.com/Stebalien/tempfile), safe temporary files. MIT or Apache-2.0.

### Security

- [argon2](https://github.com/RustCrypto/password-hashes), turning a password into a key. MIT or Apache-2.0.
- [chacha20poly1305](https://github.com/RustCrypto/AEADs), encrypting notes and backups. Apache-2.0 or MIT.
- [aead-stream](https://github.com/RustCrypto/AEADs), encrypting large files in parts. Apache-2.0 or MIT.
- [hkdf, hmac, sha1 and sha2](https://github.com/RustCrypto), key derivation and hashes. MIT or Apache-2.0.
- [hpke](https://github.com/rozbb/rust-hpke), sharing keys between people. MIT or Apache-2.0.
- [opaque-ke](https://github.com/facebook/opaque-ke), signing in without sending the password. Apache-2.0 or MIT.
- [ed25519-dalek](https://github.com/dalek-cryptography/curve25519-dalek), checking signatures. BSD-3-Clause.
- [minisign-verify](https://github.com/jedisct1/rust-minisign-verify), checking app updates. MIT.
- [rand and getrandom](https://github.com/rust-random), random numbers for keys. MIT or Apache-2.0.
- [zeroize](https://github.com/RustCrypto/utils), wiping keys from memory. Apache-2.0 or MIT.
- [keyring](https://github.com/open-source-cooperative/keyring-rs), the system keychain. MIT or Apache-2.0.
- [base64](https://github.com/marshallpierce/rust-base64), text forms of keys and data. MIT or Apache-2.0.
- [OpenSSL](https://www.openssl.org/), under SQLCipher. Apache-2.0.
- [wasm-bindgen](https://wasm-bindgen.github.io/wasm-bindgen/), the encryption in the web page. MIT or Apache-2.0.

### Server

- [axum](https://github.com/tokio-rs/axum), the web server. MIT.
- [tokio](https://tokio.rs/), running many things at once. MIT.
- [tracing and tracing-subscriber](https://github.com/tokio-rs/tracing), logs. MIT.
- [webauthn-rs](https://github.com/kanidm/webauthn-rs), passkeys. MPL-2.0.
- [reqwest](https://github.com/seanmonstar/reqwest), update checks. MIT or Apache-2.0.
- [qrcode](https://github.com/kennytm/qrcode-rust), QR codes. MIT or Apache-2.0.
- [toml](https://github.com/toml-rs/toml), reading the settings file. MIT or Apache-2.0.
- [url](https://github.com/servo/rust-url), web addresses. MIT or Apache-2.0.
- [data-encoding](https://github.com/ia0/data-encoding), text forms of binary data. MIT.
- [futures-core](https://github.com/rust-lang/futures-rs), asynchronous streams. MIT or Apache-2.0.
- [rpassword](https://github.com/conradkleinespel/rpassword), typing a password in the terminal. Apache-2.0.

### Fonts and icons

- [Hanken Grotesk](https://fontsource.org/fonts/hanken-grotesk), the default font. OFL-1.1.
- [Atkinson Hyperlegible Next](https://fontsource.org/fonts/atkinson-hyperlegible-next), an easy to read font. OFL-1.1.
- [Noto Sans Math](https://fontsource.org/fonts/noto-sans-math), the arrows. OFL-1.1.
- [Noto Sans Symbols 2](https://fontsource.org/fonts/noto-sans-symbols-2), more arrows. OFL-1.1.
- [Ubuntu Mono](https://fontsource.org/fonts/ubuntu-mono), the code font. UFL-1.0.
- [Ubuntu](https://fontsource.org/fonts/ubuntu), a font to pick in the settings, downloaded when picked. UFL-1.0.
- [JetBrains Mono](https://fontsource.org/fonts/jetbrains-mono), a code font to pick in the settings, downloaded when picked. OFL-1.1.
- [OpenDyslexic](https://opendyslexic.org/), the dyslexia friendly font, by Abbie Gonzalez. OFL-1.1.
- [Fontsource](https://fontsource.org/), the font files. Each font under its own license, mostly OFL-1.1.
- [Lucide](https://lucide.dev/), the icons. ISC.
- [Phosphor Icons](https://phosphoricons.com/), a second icon set. MIT.
