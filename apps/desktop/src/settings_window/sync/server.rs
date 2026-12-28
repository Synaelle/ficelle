// SPDX-License-Identifier: AGPL-3.0-or-later

//! The server's side of the page Sync: signing in to one, how the sync with
//! it stands, and leaving it.

use std::sync::Arc;

use app_protocol::PROTOCOL_VERSION;
use app_protocol::files::FilesInfo;
use app_protocol::security::SecondFactor;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::{
    AnyElement, AnyWindowHandle, App, ClipboardItem, Context, Entity, FontWeight, IntoElement,
    Role, SharedString, TestSupportExt as _, Window, div, prelude::*, relative,
};

use super::super::controls::{
    self, Outcome, choice_menu, field, group, inside, muted, outcome, password, press_row, row,
    switch, tick,
};
use super::settings_row;
use crate::errors::{Shown, code};
use crate::hub::hub;
use crate::icons::{Icon, icon};
use crate::look::{s, skin};
use crate::settings::{change, prefs};
use crate::sync::account::{Older, Server, SignedIn};
use crate::sync::browser::{Code, Page};
use crate::sync::sign_in::{Pending, SignInError};
use crate::sync::state::{SignInEnded, apart, ask_server, engines, syncing};
use crate::sync::{Standing, SyncStatus};
use crate::text::{count, fill, t};
use crate::transfers;
use crate::ui::{boxed_field, button, icon_button};
use crate::when::{bytes, duration, stamp};
use crate::workspace::refusal;

/// The codes of a second step a server takes before the sign-in is over.
const TRIES: u8 = 5;

/// A sign-in that waits for its second step.
struct Second {
    waiting: Arc<Pending>,
    methods: Vec<SecondFactor>,
    method: usize,
    tried: u8,
}

/// A sign-in that waits for a browser.
enum Elsewhere {
    /// The page that this computer's browser was given.
    Browser(String),
    /// A code to type in another device's.
    Code(Code),
}

/// A file the server refused, its note and why.
type Refused = (String, String, String);

pub(super) struct ServerTab {
    window: AnyWindowHandle,
    address: Entity<InputState>,
    username: Entity<InputState>,
    password: Entity<InputState>,
    code: Entity<InputState>,
    /// The server that answered at the address typed.
    checked: Option<Server>,
    /// The server the notes are linked to, once it answered.
    linked: Option<Server>,
    /// A server without https is to be used all the same.
    plain_ok: bool,
    second: Option<Second>,
    elsewhere: Option<Elsewhere>,
    copied: bool,
    busy: bool,
    failed: Option<Outcome>,
    /// Disconnect was pressed once.
    leaving: bool,
    details: bool,
    files: Option<FilesInfo>,
    refused: Vec<Refused>,
    /// The server, and the passes of the files that what is shown was read
    /// after.
    read_for: Option<(Option<String>, usize)>,
}

fn explained(error: &SignInError) -> Outcome {
    /// Those with words of their own, the others say the server's.
    const KNOWN: [&str; 22] = [
        "offline",
        "empty",
        "invalid",
        "insecure",
        "badCredentials",
        "lockedOut",
        "rateLimited",
        "accountDisabled",
        "secondFactorInvalid",
        "totpInvalid",
        "keys",
        "passkeyOnly",
        "certificate",
        "downgraded",
        "expired",
        "updateApp",
        "updateServer",
        "setupPending",
        "locked",
        "devicesPaired",
        "cancelled",
        "browser",
    ];
    let own = error.code.as_str();
    let reason = match error.retry_after_seconds {
        Some(wait) if own == "lockedOut" && wait > 0 => {
            let minutes = wait.div_ceil(60).to_string();
            fill("sync.error.lockedOutFor", &[("minutes", &minutes)])
        }
        _ if KNOWN.contains(&own) => t(&format!("sync.error.{own}")),
        _ => fill("errors.unknownDetail", &[("detail", &error.message)]),
    };
    Outcome::Failed(Shown {
        reason,
        code: Some(code("SYNC", own).into()),
    })
}

/// An error the app finds by itself, by the name of its text.
fn own_error(name: &str) -> Outcome {
    Outcome::Failed(Shown {
        reason: t(&format!("sync.error.{name}")),
        code: Some(code("SYNC", name).into()),
    })
}

fn method_name(method: SecondFactor) -> SharedString {
    t(match method {
        SecondFactor::RecoveryCode => "sync.method.recoveryCode",
        SecondFactor::Passkey => "sync.method.passkey",
        _ => "sync.method.totp",
    })
}

/// Shows a page in the browser.
fn browse(url: &str, cx: &App) {
    // a test follows it by itself, nothing shows on the screen
    if crate::hidden() {
        eprintln!("for the browser: {url}");
    } else {
        cx.open_url(url);
    }
}

impl ServerTab {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut made = |masked: bool, name: &str, cx: &mut Context<Self>| {
            let field = cx.new(|cx| {
                InputState::new(window, cx)
                    .masked(masked)
                    .placeholder(t(name))
            });
            cx.subscribe(&field, |this, _, event, cx| match event {
                InputEvent::Change => cx.notify(),
                InputEvent::PressEnter { .. } => this.enter(cx),
                _ => {}
            })
            .detach();
            field
        };
        let address = made(false, "sync.address", cx);
        let username = made(false, "sync.username", cx);
        let password = made(true, "sync.password", cx);
        let code = made(false, "sync.code", cx);
        let syncing = syncing(cx);
        cx.observe(&syncing, |this, _, cx| this.follow(cx)).detach();
        cx.subscribe_in(
            &syncing,
            window,
            |this, _, ended: &SignInEnded, window, cx| {
                this.elsewhere = None;
                match &ended.0 {
                    Ok(()) => this.reset(cx),
                    Err(err) => this.failed = Some(explained(err)),
                }
                // the browser is in front
                if !crate::hidden() {
                    window.activate_window();
                }
                cx.notify();
            },
        )
        .detach();
        let mut tab = Self {
            window: window.window_handle(),
            address,
            username,
            password,
            code,
            checked: None,
            linked: None,
            plain_ok: false,
            second: None,
            elsewhere: None,
            copied: false,
            busy: false,
            failed: None,
            leaving: false,
            details: false,
            files: None,
            refused: Vec::new(),
            read_for: None,
        };
        tab.follow(cx);
        tab
    }

    /// Asks a server that is linked who it is, and reads what it says of the
    /// files again after each round.
    fn follow(&mut self, cx: &mut Context<Self>) {
        let now = {
            let syncing = syncing(cx);
            let syncing = syncing.read(cx);
            (syncing.server.server.clone(), syncing.passes)
        };
        let before = self
            .read_for
            .as_ref()
            .and_then(|(server, _)| server.clone());
        if before != now.0 {
            self.linked = None;
            if let Some(server) = &now.0 {
                let answer = ask_server(server, cx);
                cx.spawn(async move |this, cx| {
                    // one that does not answer is only not told of
                    if let Ok(server) = answer.await {
                        let _ = this.update(cx, |this, cx| {
                            this.linked = Some(server);
                            cx.notify();
                        });
                    }
                })
                .detach();
            }
        }
        if self.read_for.as_ref() != Some(&now) {
            self.files = engines(cx).and_then(|engines| engines.server.files_info());
            let notes = hub(cx).read(cx).notes();
            let read = notes.map(|notes| notes.quietly(|s| s.store.refused_attachments()));
            self.refused = read.and_then(Result::ok).unwrap_or_default();
            self.read_for = Some(now);
        }
        cx.notify();
    }

    /// The server that is signed in to, checked just now or linked before.
    fn target(&self, cx: &App) -> Option<String> {
        let checked = self.checked.as_ref().map(|server| server.address.clone());
        checked.or_else(|| syncing(cx).read(cx).server.server.clone())
    }

    /// Everything that is sent could be read on the way, and nobody said to
    /// go on.
    fn too_plain(&self, cx: &App) -> bool {
        let plain = |address: String| address.starts_with("http://");
        self.target(cx).is_some_and(plain) && !self.plain_ok
    }

    /// The server has a page of its own to sign in on.
    fn by_browser(&self) -> bool {
        let server = self.checked.as_ref().or(self.linked.as_ref());
        server.is_some_and(|server| server.sign_in_page)
    }

    fn typed(field: &Entity<InputState>, cx: &App) -> String {
        field.read(cx).value().trim().to_owned()
    }

    /// Forgets a sign-in that is over, or given up.
    fn reset(&mut self, cx: &mut Context<Self>) {
        self.stop_waiting(cx);
        self.checked = None;
        self.plain_ok = false;
        self.second = None;
        self.failed = None;
        self.leaving = false;
        // once whatever led here is done with the window
        let (window, fields) = (self.window, [self.password.clone(), self.code.clone()]);
        cx.defer(move |cx| {
            let _ = window.update(cx, |_, window, cx| {
                for own in fields {
                    own.update(cx, |field, cx| field.set_value("", window, cx));
                }
            });
        });
        cx.notify();
    }

    fn stop_waiting(&mut self, cx: &App) {
        if self.elsewhere.take().is_some()
            && let Some(engines) = engines(cx)
        {
            engines.server.stop_waiting();
        }
    }

    /// Does what waits for the server, and then `done` with what came of it.
    fn run<T: Send + 'static>(
        &mut self,
        ask: impl FnOnce(&crate::sync::Sync) -> Result<T, SignInError> + Send + 'static,
        cx: &mut Context<Self>,
        done: impl FnOnce(&mut Self, T, &mut Context<Self>) + 'static,
    ) {
        let Some(engines) = engines(cx).filter(|_| !self.busy) else {
            return;
        };
        self.busy = true;
        self.failed = None;
        cx.notify();
        let answer = apart(move || ask(&engines.server));
        cx.spawn(async move |this, cx| {
            let stopped = || Err(SignInError::new("internal", "the call stopped short"));
            let answer = answer.await.unwrap_or_else(stopped);
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                match answer {
                    Ok(answer) => done(this, answer, cx),
                    Err(err) => this.refused_sign_in(&err),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn refused_sign_in(&mut self, error: &SignInError) {
        self.failed = Some(explained(error));
        if let Some(second) = &mut self.second {
            second.tried += 1;
            // the server takes no more codes for this sign-in: it begins
            // again with the password
            if error.code == "expired" || second.tried >= TRIES {
                self.second = None;
            }
        }
    }

    /// Enter in a field does what the button under it does.
    fn enter(&mut self, cx: &mut Context<Self>) {
        let state = syncing(cx).read(cx).server.state;
        if self.second.is_some() {
            self.give_code(cx);
        } else if self.checked.is_some() || state == Standing::SignedOut {
            self.sign_in(cx);
        } else {
            self.check(cx);
        }
    }

    fn check(&mut self, cx: &mut Context<Self>) {
        let address = Self::typed(&self.address, cx);
        if self.busy || address.is_empty() {
            return;
        }
        self.busy = true;
        self.failed = None;
        cx.notify();
        let answer = ask_server(&address, cx);
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                match answer {
                    Ok(server) if server.apart().is_some() => {
                        this.failed = Some(own_error("incompatible"));
                    }
                    Ok(server) => this.checked = Some(server),
                    Err(err) => this.failed = Some(explained(&err)),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn can_sign_in(&self, cx: &App) -> bool {
        !self.busy
            && !self.too_plain(cx)
            && !Self::typed(&self.username, cx).is_empty()
            && !self.password.read(cx).value().is_empty()
    }

    fn sign_in(&mut self, cx: &mut Context<Self>) {
        let Some(server) = self.target(cx).filter(|_| self.can_sign_in(cx)) else {
            return;
        };
        if self.by_browser() {
            return;
        }
        let username = Self::typed(&self.username, cx);
        let password = zeroize::Zeroizing::new(self.password.read(cx).value().to_string());
        self.run(
            move |sync| sync.sign_in(&server, &username, &password),
            cx,
            |this, answer, cx| match answer {
                SignedIn::Done => this.reset(cx),
                SignedIn::SecondFactor(waiting, methods) => {
                    this.second = Some(Second {
                        waiting,
                        methods,
                        method: 0,
                        tried: 0,
                    });
                }
            },
        );
    }

    fn give_code(&mut self, cx: &mut Context<Self>) {
        let code = Self::typed(&self.code, cx);
        let Some(second) = self.second.as_ref().filter(|_| !code.is_empty()) else {
            return;
        };
        let (waiting, method) = (second.waiting.clone(), second.methods[second.method]);
        self.run(
            move |sync| sync.second_factor(&waiting, method, &code),
            cx,
            |this, (), cx| this.reset(cx),
        );
    }

    fn open_browser(&mut self, cx: &mut Context<Self>) {
        let Some(server) = self.target(cx).filter(|_| !self.too_plain(cx)) else {
            return;
        };
        let page = Page {
            done: t("sync.browserDone").to_string(),
            failed: t("sync.browserFailed").to_string(),
        };
        self.run(
            move |sync| sync.begin_browser(&server, page),
            cx,
            |this, url, cx| {
                browse(&url, cx);
                this.copied = false;
                this.elsewhere = Some(Elsewhere::Browser(url));
            },
        );
    }

    fn ask_code(&mut self, cx: &mut Context<Self>) {
        let Some(server) = self.target(cx).filter(|_| !self.too_plain(cx)) else {
            return;
        };
        self.run(
            move |sync| sync.begin_code(&server),
            cx,
            |this, code, _| {
                this.copied = false;
                this.elsewhere = Some(Elsewhere::Code(code));
            },
        );
    }

    fn copy_link(&mut self, cx: &mut Context<Self>) {
        let url = match &self.elsewhere {
            Some(Elsewhere::Browser(url)) => url.clone(),
            Some(Elsewhere::Code(code)) => code.url.clone(),
            None => return,
        };
        cx.write_to_clipboard(ClipboardItem::new_string(url));
        self.copied = true;
        cx.notify();
    }

    fn disconnect(&mut self, cx: &mut Context<Self>) {
        self.leaving = false;
        self.run(crate::sync::Sync::disconnect, cx, |this, (), cx| {
            this.reset(cx);
        });
    }

    // --- signing in

    /// The button that leaves the server, which asks once more.
    fn leave(&self, cx: &mut Context<Self>) -> AnyElement {
        if !self.leaving {
            return button("disconnect", t("sync.disconnect"))
                .disabled(self.busy)
                .on_press(cx.listener(|this, _, _, cx| {
                    this.leaving = true;
                    cx.notify();
                }))
                .into_any_element();
        }
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(s(8.))
            .child(
                button("disconnect-confirm", t("sync.disconnectConfirm"))
                    .on_press(cx.listener(|this, _, _, cx| this.disconnect(cx))),
            )
            .child(
                button("disconnect-cancel", t("common.cancel")).on_press(cx.listener(
                    |this, _, _, cx| {
                        this.leaving = false;
                        cx.notify();
                    },
                )),
            )
            // under them: the buttons stay where the first press was
            .child(muted(t("sync.disconnectHelp"), cx).w_full())
            .into_any_element()
    }

    fn address_step(&self, cx: &mut Context<Self>) -> AnyElement {
        let name = t("sync.address");
        let go = if self.busy {
            "sync.checking"
        } else {
            "sync.continue"
        };
        let empty = Self::typed(&self.address, cx).is_empty();
        controls::page("server-address")
            .child(field(name.clone(), boxed_field(&self.address, name, cx)))
            .child(
                div().flex().child(
                    button("check-server", t(go))
                        .primary()
                        .disabled(self.busy || empty)
                        .on_press(cx.listener(|this, _, _, cx| this.check(cx))),
                ),
            )
            .into_any_element()
    }

    fn second_step(&self, second: &Second, cx: &mut Context<Self>) -> AnyElement {
        let name = method_name(second.methods[second.method]);
        let view = cx.entity();
        let names: Vec<_> = second.methods.iter().copied().map(method_name).collect();
        let several = (names.len() > 1).then(|| {
            let picked = choice_menu(
                "second-method",
                t("sync.secondFactorMethod"),
                names,
                second.method,
                210.,
                cx,
                move |at, _, cx| {
                    view.update(cx, |this, cx| {
                        if let Some(second) = &mut this.second {
                            second.method = at;
                        }
                        cx.notify();
                    });
                },
            );
            row(t("sync.secondFactorMethod")).control(picked)
        });
        let empty = Self::typed(&self.code, cx).is_empty();
        controls::page("server-second")
            .child(
                group()
                    .title(t("sync.secondFactorHelp"))
                    .children(several)
                    .child(inside().child(field(name.clone(), boxed_field(&self.code, name, cx)))),
            )
            .child(
                div()
                    .flex()
                    .gap(s(8.))
                    .child(
                        button("give-code", t("sync.signIn"))
                            .primary()
                            .disabled(self.busy || empty)
                            .on_press(cx.listener(|this, _, _, cx| this.give_code(cx))),
                    )
                    .child(
                        button("cancel", t("common.cancel"))
                            .on_press(cx.listener(|this, _, _, cx| this.reset(cx))),
                    ),
            )
            .into_any_element()
    }

    /// The advice about versions. It is only advice: the two still sync.
    fn version_note(server: Option<&Server>) -> Option<SharedString> {
        Some(t(match server?.behind(app_brand::VERSION)? {
            Older::Server => "sync.version_serverOlder",
            Older::App => "sync.version_serverNewer",
        }))
    }

    /// How to sign in: with the browser, a code, or a form.
    fn way(&self, cx: &mut Context<Self>) -> AnyElement {
        match &self.elsewhere {
            Some(Elsewhere::Browser(_)) => row(t("sync.browserWaiting")).into_any_element(),
            Some(Elsewhere::Code(own)) => {
                let step = fill("sync.codeComputerStep", &[("page", &own.page)]);
                inside()
                    .child(step)
                    .child(
                        div()
                            .id("sign-in-code")
                            .test_support()
                            .role(Role::Label)
                            .aria_label(own.letters.clone())
                            .text_size(s(24.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(own.letters.clone()),
                    )
                    .child(muted(t("sync.codeLasts"), cx))
                    .into_any_element()
            }
            None => {
                let (name, secret) = (t("sync.username"), t("sync.password"));
                let hidden = password("show-password", &self.password, secret.clone(), true, cx);
                inside()
                    .child(field(name.clone(), boxed_field(&self.username, name, cx)))
                    .child(field(secret, hidden))
                    .into_any_element()
            }
        }
    }

    fn sign_in_step(&self, status: &SyncStatus, cx: &mut Context<Self>) -> AnyElement {
        let signed_out = status.state == Standing::SignedOut;
        let by_browser = self.by_browser();
        let plain = self
            .target(cx)
            .is_some_and(|server| server.starts_with("http://"));
        let held = self.busy || self.too_plain(cx);
        let target = self.target(cx).unwrap_or_default();
        let server = group().title(fill("sync.signInTo", &[("server", &target)]));
        let server = match Self::version_note(self.checked.as_ref()) {
            Some(note) => server.note(note),
            None => server,
        };
        let up = self.checked.as_ref().map(|server| {
            let said = format!("{}, {}", t("sync.serverUp"), server.version);
            row(t("sync.serverState")).control(muted(said, cx))
        });
        let way = (!by_browser || self.elsewhere.is_some()).then(|| self.way(cx));
        let shown = up.is_some() || way.is_some();
        let view = cx.entity();
        let warned = plain.then(|| {
            div()
                .flex()
                .flex_col()
                .gap(s(8.))
                .items_start()
                .max_w(s(640.))
                .child(
                    div()
                        .id("plain-warning")
                        .test_support()
                        .role(Role::Alert)
                        .aria_label(t("sync.plainWarning"))
                        .text_color(skin(cx).warning)
                        .child(t("sync.plainWarning")),
                )
                .child(tick(
                    "plain-confirm",
                    t("sync.plainConfirm"),
                    self.plain_ok,
                    cx,
                    move |on, _, cx| {
                        view.update(cx, |this, cx| {
                            this.plain_ok = on;
                            cx.notify();
                        });
                    },
                ))
        });
        let buttons = div().flex().flex_wrap().gap(s(8.));
        let copy = if self.copied {
            "sync.linkCopied"
        } else {
            "sync.copyLink"
        };
        let copy = button("copy-link", t(copy))
            .icon(Icon::Copy)
            .on_press(cx.listener(|this, _, _, cx| this.copy_link(cx)));
        let buttons = match &self.elsewhere {
            Some(Elsewhere::Browser(_)) => buttons
                .child(
                    button("browser-again", t("sync.browserAgain"))
                        .primary()
                        .disabled(held)
                        .on_press(cx.listener(|this, _, _, cx| this.open_browser(cx))),
                )
                .child(copy),
            Some(Elsewhere::Code(_)) => buttons.child(copy),
            None if by_browser => buttons
                .child(
                    button("browser", t("sync.browserSignIn"))
                        .primary()
                        .disabled(held)
                        .on_press(cx.listener(|this, _, _, cx| this.open_browser(cx))),
                )
                .child(
                    button("use-code", t("sync.codeInstead"))
                        .disabled(held)
                        .on_press(cx.listener(|this, _, _, cx| this.ask_code(cx))),
                ),
            None => {
                let name = if self.busy {
                    "sync.signingIn"
                } else {
                    "sync.signIn"
                };
                buttons.child(
                    button("sign-in", t(name))
                        .primary()
                        .disabled(!self.can_sign_in(cx))
                        .on_press(cx.listener(|this, _, _, cx| this.sign_in(cx))),
                )
            }
        };
        let buttons = if self.elsewhere.is_some() {
            buttons.child(button("cancel", t("common.cancel")).on_press(cx.listener(
                |this, _, _, cx| {
                    this.stop_waiting(cx);
                    cx.notify();
                },
            )))
        } else if signed_out {
            buttons.child(self.leave(cx))
        } else {
            buttons.child(
                button("back", t("common.back"))
                    .on_press(cx.listener(|this, _, _, cx| this.reset(cx))),
            )
        };
        controls::page("server-sign-in")
            .when(signed_out, |this| {
                this.child(super::notice(
                    "signed-out",
                    Icon::Warning,
                    t("sync.signedOutHelp"),
                    None,
                    cx,
                ))
            })
            .when(shown, |this| this.child(server.children(up).children(way)))
            .children(outcome("server-error", self.failed.as_ref(), cx))
            .children(warned)
            .child(buttons)
            .into_any_element()
    }

    // --- linked

    /// How it stands, in words, and what is wrong with it.
    fn standing(&self, status: &SyncStatus, cx: &mut Context<Self>) -> AnyElement {
        let look = skin(cx).clone();
        let moves = matches!(
            status.state,
            Standing::Synced | Standing::Syncing | Standing::Pending
        );
        let moving = if moves {
            transfers::lines(&syncing(cx).read(cx).moving)
        } else {
            Vec::new()
        };
        let drawn = match status.state {
            _ if !moving.is_empty() => Icon::Syncing,
            Standing::Synced => Icon::Synced,
            Standing::Syncing | Standing::Pending => Icon::Syncing,
            Standing::Offline | Standing::Off => Icon::Offline,
            Standing::Error | Standing::SignedOut => Icon::Conflict,
        };
        let lines = if moving.is_empty() {
            vec![t(status.state.key())]
        } else {
            moving
        };
        let said: SharedString = lines.join(", ").into();
        let kind = if status.e2ee {
            "sync.kindE2ee"
        } else {
            "sync.kindStandard"
        };
        let waits = matches!(status.state, Standing::Pending | Standing::Offline);
        let pending = usize::try_from(status.pending).unwrap_or(0);
        let wrong = (status.state == Standing::Error).then(|| match status.clock_off {
            Some(by) => {
                let key = if by > 0 {
                    "sync.clockAhead"
                } else {
                    "sync.clockBehind"
                };
                Shown {
                    reason: fill(key, &[("amount", &duration(by))]),
                    code: None,
                }
            }
            None => Shown {
                reason: status.error.clone().unwrap_or_default().into(),
                code: Some(code("SYNC", status.error_kind.unwrap_or("failed")).into()),
            },
        });
        let wrong = wrong.map(Outcome::Failed);
        let rejected = usize::try_from(status.rejected).unwrap_or(0);
        div()
            .flex()
            .items_center()
            .gap(s(12.))
            .px(s(12.))
            .py(s(12.))
            .child(
                div()
                    .flex_none()
                    .text_color(if drawn == Icon::Conflict {
                        look.danger
                    } else {
                        look.muted
                    })
                    .child(icon(drawn, s(16.))),
            )
            .child(
                div()
                    .id("sync-state")
                    .test_support()
                    .role(Role::Status)
                    .aria_label(said)
                    .flex_1()
                    .min_w_0()
                    .children(
                        lines
                            .into_iter()
                            .map(|line| div().font_weight(FontWeight::SEMIBOLD).child(line)),
                    )
                    .child(muted(t(kind), cx))
                    .when(waits && pending > 0, |this| {
                        this.child(muted(count("sync.pendingCount", pending, &[]), cx))
                    })
                    .children(outcome("sync-wrong", wrong.as_ref(), cx))
                    .when(rejected > 0, |this| {
                        this.child(count("sync.rejected", rejected, &[]))
                    }),
            )
            .child(
                icon_button("server-sync-now", Icon::Syncing, t("sync.now"))
                    .disabled(status.state == Standing::Syncing)
                    .on_press(|_, _, cx| {
                        if let Some(engines) = engines(cx) {
                            engines.server.now();
                        }
                    }),
            )
            .into_any_element()
    }

    fn more(&self, status: &SyncStatus, cx: &App) -> Vec<AnyElement> {
        let last = status
            .last_sync_at
            .map_or_else(|| t("sync.never"), |at| stamp(at, prefs(cx).clock));
        let connection = if status.live {
            "sync.live"
        } else {
            "sync.everyMinute"
        };
        let said = |name: &str, value: SharedString| {
            row(t(name)).control(muted(value, cx)).into_any_element()
        };
        let speaks = |version: &str, protocol: &str| {
            fill(
                "sync.versionLine",
                &[("version", version), ("protocol", protocol)],
            )
        };
        let mut rows = vec![
            said(
                "sync.server",
                status.server.clone().unwrap_or_default().into(),
            ),
            said(
                "sync.account",
                status.username.clone().unwrap_or_default().into(),
            ),
            said("sync.lastSync", last),
            said("sync.connection", t(connection)),
        ];
        if let Some(server) = &self.linked {
            let own = PROTOCOL_VERSION.to_string();
            rows.push(said("sync.thisApp", speaks(app_brand::VERSION, &own)));
            let theirs = speaks(&server.version, &server.protocols());
            rows.push(said("sync.serverVersion", theirs));
        }
        rows
    }

    fn files(&self, cx: &App) -> Option<AnyElement> {
        let look = skin(cx).clone();
        let info = self.files.as_ref()?;
        let (used, quota) = (info.usage.used_bytes, info.policy.quota_bytes);
        let said = if quota > 0 {
            fill(
                "files.usedOf",
                &[("used", &bytes(used)), ("quota", &bytes(quota))],
            )
        } else {
            fill("files.used", &[("used", &bytes(used))])
        };
        #[expect(clippy::cast_precision_loss, reason = "a bar of a few pixels")]
        let share = (quota > 0).then(|| (used as f32 / quota as f32).min(1.));
        let meter = share.map(|share| {
            div()
                .id("storage")
                .test_support()
                .role(Role::Meter)
                .aria_label(t("files.title"))
                .aria_min_numeric_value(0.)
                .aria_max_numeric_value(100.)
                .aria_numeric_value(f64::from((share * 100.).round()))
                .w(s(120.))
                .h(s(6.))
                .rounded(s(3.))
                .overflow_hidden()
                .bg(look.border)
                .child(div().h_full().w(relative(share)).bg(if share >= 0.9 {
                    look.danger
                } else {
                    look.accent
                }))
        });
        let usage = row(said);
        let usage = match meter {
            Some(meter) => usage.control(meter),
            None => usage,
        };
        let refused = self.refused.iter().map(|(name, note, why)| {
            let note = if note.trim().is_empty() {
                t("note.untitled")
            } else {
                note.clone().into()
            };
            row(name.clone()).help(format!("{note}, {}", refusal(why)).into())
        });
        let files = group()
            .title(t("files.title"))
            .child(usage)
            .children(refused);
        Some(if self.refused.is_empty() {
            files.into_any_element()
        } else {
            files
                .note(count("files.refused", self.refused.len(), &[]))
                .into_any_element()
        })
    }

    fn linked(&self, status: &SyncStatus, cx: &mut Context<Self>) -> AnyElement {
        let apart = self.linked.as_ref().and_then(Server::apart);
        // always there while the versions do not work together
        let details = self.details || apart.is_some();
        let more = if details {
            self.more(status, cx)
        } else {
            Vec::new()
        };
        let problem = apart.map(|older| {
            own_error(match older {
                Older::App => "updateApp",
                Older::Server => "updateServer",
            })
        });
        let state = group()
            .child(self.standing(status, cx))
            .child(
                press_row("sync-details", t("sync.details"))
                    .folds(details)
                    .on_press(cx.listener(|this, _, _, cx| {
                        this.details = !this.details;
                        cx.notify();
                    })),
            )
            .children(more);
        let state = match Self::version_note(self.linked.as_ref()) {
            Some(note) => state.note(note),
            None => state,
        };
        let name = t("sync.coediting");
        let own = prefs(cx).coediting && status.coediting;
        let together = switch("coediting", name.clone(), own, |on, _, cx| {
            change(cx, |prefs| prefs.coediting = on);
        })
        .disabled(!status.coediting);
        let edits = group()
            .title(t("sync.more"))
            .child(row(name).control(together))
            .child(settings_row(cx));
        let edits = if status.coediting {
            edits
        } else {
            edits.note(t("sync.coeditingOff"))
        };
        controls::page("server-linked")
            .child(state)
            .children(outcome("sync-versions", problem.as_ref(), cx))
            .child(edits)
            .children(self.files(cx))
            .child(div().flex().child(self.leave(cx)))
            .into_any_element()
    }
}

impl Render for ServerTab {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let status = syncing(cx).read(cx).server.clone();
        let signs_in = self.second.is_none()
            && (status.state == Standing::SignedOut
                || status.state == Standing::Off && self.checked.is_some());
        // beside the fields it is about, else under everything
        let failed = self.failed.as_ref().filter(|_| !signs_in);
        let failed = outcome("server-error", failed, cx);
        let body = match (status.state, &self.second) {
            (_, Some(second)) => self.second_step(second, cx),
            _ if signs_in => self.sign_in_step(&status, cx),
            (Standing::Off, None) => self.address_step(cx),
            _ => self.linked(&status, cx),
        };
        controls::page("sync-server").child(body).children(failed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn error(code: &str, wait: Option<u64>) -> SignInError {
        SignInError {
            retry_after_seconds: wait,
            ..SignInError::new(code, "the server's words")
        }
    }

    fn said(error: &SignInError) -> (String, String) {
        match explained(error) {
            Outcome::Failed(error) => (error.reason.to_string(), error.code.unwrap().to_string()),
            Outcome::Done(_) => unreachable!("it failed"),
        }
    }

    #[test]
    fn a_failed_sign_in_says_why_with_its_code() {
        let wrong = said(&error("badCredentials", None));
        assert_eq!(wrong.0, "Wrong username or password.");
        assert_eq!(wrong.1, "SYNC-BAD-CREDENTIALS");
        assert_eq!(
            said(&error("lockedOut", Some(61))).0,
            "Too many tries. Wait 2 min."
        );
        assert_eq!(
            said(&error("lockedOut", None)).0,
            "Too many tries. Wait a moment."
        );
        // one this version does not know says the server's words
        assert!(
            said(&error("newThing", None))
                .0
                .contains("the server's words")
        );
        assert_eq!(said(&error("newThing", None)).1, "SYNC-NEW-THING");
    }
}
