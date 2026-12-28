// SPDX-License-Identifier: AGPL-3.0-or-later

//! The page Sync of the settings: with paired devices on the same network,
//! or with a server. Notes use one or the other, never both.

mod pairing;
mod server;

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::{
    AnyElement, AnyView, App, Context, Entity, Focusable, FontWeight, Hsla, Role, SharedString,
    TestSupportExt as _, Window, div, prelude::*,
};

use super::controls::{self, Outcome, group, muted, outcome, press_row, row, segments, switch};
use super::{Section, open};
use crate::hub::hub;
use crate::icons::{Icon, icon};
use crate::look::{Skin, s, skin};
use crate::session::Failure;
use crate::settings::prefs;
use crate::sync::local::{DeviceState, LocalDevice, LocalStatus};
use crate::sync::state::{apart, engines, syncing};
use crate::sync::{Standing, settings as synced};
use crate::text::{fill, t};
use crate::ui::{boxed_field, button, icon_button};
use crate::when::{duration, stamp};

use pairing::Side;
use server::ServerTab;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Way {
    Network,
    Server,
}

struct Page {
    /// The way picked, until the page is closed.
    picked: Option<Way>,
    /// The device whose page is open, by its key.
    viewing: Option<String>,
    /// Forgetting it was pressed once.
    forgetting: bool,
    /// The field for another name of this device.
    renaming: Option<Entity<InputState>>,
    failed: Option<Outcome>,
    server: Entity<ServerTab>,
}

pub fn page(window: &mut Window, cx: &mut App) -> AnyView {
    cx.new(|cx| Page::new(window, cx)).into()
}

/// The names of its rows, for the search.
pub fn words(cx: &App) -> Vec<SharedString> {
    let names = [
        "sync.tabLocal",
        "sync.tabServer",
        "sync.syncSettings",
        "local.devices",
        "local.pair",
        "local.haveCode",
        "local.thisDevice",
    ];
    let mut words: Vec<_> = names.into_iter().map(t).collect();
    let syncing = syncing(cx);
    let devices = syncing.read(cx).local.devices.iter();
    words.extend(devices.map(|device| device.name.clone().into()));
    words
}

/// What a device runs on.
fn platform(device: &LocalDevice) -> SharedString {
    match device.platform.as_str() {
        own @ ("windows" | "linux" | "android") => t(&format!("local.platform.{own}")),
        other => other.to_owned().into(),
    }
}

/// What the row of a device says about it.
fn standing(device: &LocalDevice, cx: &App) -> SharedString {
    let key = match device.state {
        DeviceState::Away | DeviceState::Waiting => {
            let Some(at) = device.last_sync_at else {
                return t("local.neverSynced");
            };
            let when = stamp(at, prefs(cx).clock);
            return fill("local.lastSynced", &[("when", &when)]);
        }
        DeviceState::Syncing => "syncing",
        DeviceState::Synced => "synced",
        DeviceState::NeedsUpdate => "needsUpdate",
        DeviceState::UpdateThis => "updateThis",
        DeviceState::ClockOff => "clockOff",
        DeviceState::Failed => "failed",
    };
    t(&format!("local.state.{key}"))
}

/// The colour that goes with it.
fn color(device: &LocalDevice, look: &Skin) -> Hsla {
    match device.state {
        DeviceState::Failed => look.danger,
        DeviceState::NeedsUpdate | DeviceState::UpdateThis | DeviceState::ClockOff => look.warning,
        _ if device.blocked => look.warning,
        DeviceState::Synced => look.note.callouts.tip,
        _ => look.muted,
    }
}

/// What someone has to see to, in a box with a sign.
fn notice(
    id: &'static str,
    drawn: Icon,
    title: SharedString,
    more: Option<SharedString>,
    cx: &App,
) -> impl IntoElement + use<> {
    let look = skin(cx);
    let tint = if drawn == Icon::Info {
        look.muted
    } else {
        look.warning
    };
    div()
        .id(id)
        .test_support()
        .role(Role::Note)
        .aria_label(title.clone())
        .flex()
        .gap(s(12.))
        .w_full()
        .max_w(s(640.))
        .px(s(12.))
        .py(s(12.))
        .rounded(s(8.))
        .border_1()
        .border_color(look.border)
        .bg(look.raised)
        .child(
            div()
                .flex_none()
                .pt(s(2.))
                .text_color(tint)
                .child(icon(drawn, s(16.))),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(title)
                .children(more.map(|more| muted(more, cx))),
        )
}

/// The switch for the choices that are the same on every device. It stands on
/// both tabs.
fn settings_row(cx: &App) -> impl IntoElement + use<> {
    let name = t("sync.syncSettings");
    let on = prefs(cx).sync_settings;
    let control = switch("sync-settings", name.clone(), on, |on, _, cx| {
        synced::turn(on, cx);
    });
    row(name).control(control)
}

impl Page {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let server = cx.new(|cx| ServerTab::new(window, cx));
        cx.observe(&syncing(cx), |this, syncing, cx| {
            // a device that is gone takes its page with it
            let devices = &syncing.read(cx).local.devices;
            let gone = |key: &String| !devices.iter().any(|device| device.key == *key);
            if this.viewing.as_ref().is_some_and(gone) {
                this.viewing = None;
                this.forgetting = false;
            }
            cx.notify();
        })
        .detach();
        Self {
            picked: None,
            viewing: None,
            forgetting: false,
            renaming: None,
            failed: None,
            server,
        }
    }

    /// Does something with the devices away from the window, and says what
    /// went wrong under the code `area`.
    fn ask(
        &mut self,
        area: &'static str,
        run: impl FnOnce(crate::sync::state::Engines) -> Result<(), Failure> + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        let Some(engines) = engines(cx) else {
            return;
        };
        self.failed = None;
        let done = apart(move || run(engines));
        cx.spawn(async move |this, cx| {
            if let Some(Err(err)) = done.await {
                let _ = this.update(cx, |this, cx| {
                    this.failed = Outcome::failed(&err, area);
                    cx.notify();
                });
            }
        })
        .detach();
    }

    // --- this device

    fn begin_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = syncing(cx).read(cx).local.name.clone();
        let field = cx.new(|cx| {
            InputState::new(window, cx)
                .default_value(name)
                .validate(|typed, _| typed.chars().count() <= pairing::NAME)
        });
        cx.subscribe(&field, |this, _, event, cx| match event {
            InputEvent::PressEnter { .. } => this.rename(cx),
            InputEvent::Change => cx.notify(),
            _ => {}
        })
        .detach();
        field.focus_handle(cx).focus(window, cx);
        self.renaming = Some(field);
        cx.notify();
    }

    fn new_name(&self, cx: &App) -> Option<String> {
        let typed = self.renaming.as_ref()?.read(cx).value();
        Some(typed.trim().to_owned()).filter(|name| !name.is_empty())
    }

    fn rename(&mut self, cx: &mut Context<Self>) {
        if let Some(name) = self.new_name(cx) {
            self.renaming = None;
            self.ask("RENAME", move |engines| engines.local.rename(&name), cx);
            cx.notify();
        }
    }

    fn this_device(&self, own: &LocalStatus, cx: &mut Context<Self>) -> AnyElement {
        let Some(field) = &self.renaming else {
            return row(t("local.thisDevice"))
                .control(
                    div()
                        .flex()
                        .items_center()
                        .gap(s(8.))
                        .child(muted(own.name.clone(), cx))
                        .child(
                            icon_button("rename-device", Icon::Pencil, t("local.rename")).on_press(
                                cx.listener(|this, _, window, cx| this.begin_rename(window, cx)),
                            ),
                        ),
                )
                .into_any_element();
        };
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(s(8.))
            .px(s(12.))
            .py(s(6.))
            .child(
                div()
                    .flex_1()
                    .min_w(s(160.))
                    .child(boxed_field(field, t("local.name"), cx)),
            )
            .child(
                button("save-name", t("local.save"))
                    .primary()
                    .disabled(self.new_name(cx).is_none())
                    .on_press(cx.listener(|this, _, _, cx| this.rename(cx))),
            )
            .child(
                button("cancel-name", t("common.cancel")).on_press(cx.listener(
                    |this, _, _, cx| {
                        this.renaming = None;
                        cx.notify();
                    },
                )),
            )
            .into_any_element()
    }

    // --- on the network

    /// What to allow for a device that is there and does not answer.
    fn firewall(device: &LocalDevice, port: Option<u16>, cx: &App) -> AnyElement {
        let name = [("name", device.name.as_str())];
        let lead = fill("local.blocked.lead", &name);
        let port = port.map_or_default(|port| port.to_string());
        let look = skin(cx);
        div()
            .flex()
            .flex_col()
            .gap(s(8.))
            .w_full()
            .max_w(s(640.))
            .child(notice("firewall", Icon::Warning, lead, None, cx))
            .child(if cfg!(windows) {
                muted(t("local.blocked.windows"), cx)
            } else {
                muted(fill("local.blocked.linux", &[("port", &port)]), cx).child(
                    div()
                        .mt(s(8.))
                        .p(s(12.))
                        .rounded(s(4.))
                        .bg(look.note.code)
                        .text_color(look.text)
                        .font_family(look.code_font.clone())
                        .child(format!("sudo ufw allow {port}/tcp"))
                        .child("sudo ufw allow 5353/udp"),
                )
            })
            .child(muted(fill("local.blocked.other", &name), cx))
            .into_any_element()
    }

    fn devices(own: &LocalStatus, cx: &mut Context<Self>) -> AnyElement {
        let look = skin(cx).clone();
        let list = group().title(t("local.devices"));
        if own.devices.is_empty() {
            return list.child(row(t("local.none"))).into_any_element();
        }
        let mut devices = own.devices.clone();
        devices.sort_by_cached_key(|device| (device.name.to_lowercase(), device.key.clone()));
        list.children(devices.into_iter().map(|device| {
            let id = SharedString::from(format!("device-{}", device.key));
            press_row(id, device.name.clone())
                .help(platform(&device))
                .value(standing(&device, cx))
                .value_color(color(&device, &look))
                .on_press(cx.listener(move |this, _, _, cx| {
                    this.viewing = Some(device.key.clone());
                    this.failed = None;
                    cx.notify();
                }))
        }))
        .into_any_element()
    }

    fn network(&self, own: &LocalStatus, cx: &mut Context<Self>) -> AnyElement {
        let forgotten = own.forgotten_by.iter().map(|name| {
            let said = fill("local.forgottenBy", &[("name", name)]);
            notice("forgotten-by", Icon::Info, said, None, cx)
        });
        let forgotten: Vec<_> = forgotten.collect();
        let blocked = own.devices.iter().filter(|device| device.blocked);
        let blocked: Vec<_> = blocked
            .map(|device| Self::firewall(device, own.port, cx))
            .collect();
        let undiscovered = own.discovery_error.as_ref().filter(|_| own.running);
        let undiscovered =
            undiscovered.map(|error| fill("local.discoveryProblem", &[("error", error)]));
        controls::page("sync-network")
            .children(forgotten)
            .child(Self::devices(own, cx))
            .children(blocked)
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(s(8.))
                    .child(
                        button("pair-device", t("local.pair"))
                            .icon(Icon::Plus)
                            .primary()
                            .on_press(|_, window, cx| pairing::open(Side::Shows, window, cx)),
                    )
                    .child(
                        button("enter-code", t("local.haveCode"))
                            .on_press(|_, window, cx| pairing::open(Side::Types, window, cx)),
                    ),
            )
            .child(
                group()
                    .child(self.this_device(own, cx))
                    .child(settings_row(cx)),
            )
            .children(undiscovered.map(|said| notice("discovery", Icon::Warning, said, None, cx)))
            .children(outcome("sync-error", self.failed.as_ref(), cx))
            .into_any_element()
    }

    // --- one device

    fn device(
        &self,
        device: &LocalDevice,
        port: Option<u16>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let look = skin(cx).clone();
        let name = [("name", device.name.as_str())];
        let differs = matches!(
            device.state,
            DeviceState::NeedsUpdate | DeviceState::UpdateThis
        );
        let wrong = match device.state {
            DeviceState::NeedsUpdate => Some((fill("local.device.needsUpdate", &name), None)),
            DeviceState::UpdateThis => Some((t("local.device.updateThis"), None)),
            DeviceState::ClockOff => device.clock_off.map(|by| {
                let amount = duration(by);
                let said = [("name", device.name.as_str()), ("amount", &amount)];
                (
                    fill("local.device.clockOff", &said),
                    Some(t("local.device.clockOffHelp")),
                )
            }),
            _ => None,
        };
        let failed = device.state == DeviceState::Failed;
        let theirs = device.detail.clone().filter(|_| !failed);
        let theirs = theirs.unwrap_or_else(|| device.version.clone());
        let theirs = if theirs.is_empty() {
            "?".into()
        } else {
            theirs
        };
        let last = device
            .last_sync_at
            .map_or_else(|| t("sync.never"), |at| stamp(at, prefs(cx).clock));
        let title = div()
            .flex()
            .items_center()
            .gap(s(8.))
            .child(
                icon_button("leave-device", Icon::Back, t("common.back")).on_press(cx.listener(
                    |this, _, _, cx| {
                        (this.viewing, this.forgetting) = (None, false);
                        cx.notify();
                    },
                )),
            )
            .child(
                div()
                    .id("device-name")
                    .test_support()
                    .role(Role::Heading)
                    .aria_label(device.name.clone())
                    .min_w_0()
                    .text_size(s(16.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(device.name.clone()),
            );
        let about = group()
            .child(row(t("local.device.platform")).control(muted(platform(device), cx)))
            .child(row(t("local.device.lastSync")).control(muted(last, cx)))
            .child(
                row(t("local.state.label"))
                    .control(muted(standing(device, cx), cx).text_color(color(device, &look))),
            );
        // why it failed is in English, for whoever is asked about it
        let about = match device.detail.clone().filter(|_| failed) {
            Some(why) => about.note(why.into()),
            None => about,
        };
        controls::page("sync-device")
            .child(title)
            .children(
                wrong.map(|(title, more)| notice("device-notice", Icon::Warning, title, more, cx)),
            )
            .children(device.blocked.then(|| Self::firewall(device, port, cx)))
            .child(
                group()
                    .title(t("local.device.versions"))
                    .child(row(t("local.device.thisDevice")).control(muted(app_brand::VERSION, cx)))
                    .child(row(device.name.clone()).control(
                        muted(theirs, cx).when(device.state == DeviceState::NeedsUpdate, |this| {
                            this.text_color(look.warning)
                        }),
                    )),
            )
            .child(about)
            .child(self.device_buttons(device, differs, cx))
            .children(outcome("sync-error", self.failed.as_ref(), cx))
            .into_any_element()
    }

    fn device_buttons(
        &self,
        device: &LocalDevice,
        differs: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let buttons = div().flex().flex_wrap().gap(s(8.));
        if self.forgetting {
            let key = device.key.clone();
            let name = fill("local.device.forgetConfirm", &[("name", &device.name)]);
            return buttons
                .child(
                    button("forget-confirm", name)
                        .icon(Icon::Trash)
                        .on_press(cx.listener(move |this, _, _, cx| {
                            let key = key.clone();
                            (this.viewing, this.forgetting) = (None, false);
                            this.ask("FORGET", move |engines| engines.local.forget(&key), cx);
                            cx.notify();
                        })),
                )
                .child(
                    button("forget-cancel", t("common.cancel")).on_press(cx.listener(
                        |this, _, _, cx| {
                            this.forgetting = false;
                            cx.notify();
                        },
                    )),
                )
                .into_any_element();
        }
        buttons
            .child(
                button("sync-now", t("sync.now"))
                    .icon(Icon::Syncing)
                    .disabled(differs)
                    .on_press(|_, _, cx| {
                        if let Some(engines) = engines(cx) {
                            engines.local.now();
                        }
                    }),
            )
            .child(
                button("forget", t("local.device.forgetButton"))
                    .icon(Icon::Trash)
                    .on_press(cx.listener(|this, _, _, cx| {
                        this.forgetting = true;
                        cx.notify();
                    })),
            )
            .into_any_element()
    }
}

impl Render for Page {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (own, linked) = {
            let syncing = syncing(cx);
            let syncing = syncing.read(cx);
            (syncing.local.clone(), syncing.server.state != Standing::Off)
        };
        let viewed = self.viewing.as_ref();
        let viewed = viewed.and_then(|key| own.devices.iter().find(|d| d.key == *key));
        if let Some(device) = viewed {
            return self.device(device, own.port, cx);
        }
        let paired = !own.devices.is_empty();
        let way = self
            .picked
            .unwrap_or(if linked { Way::Server } else { Way::Network });
        let used = if linked { Some(1) } else { paired.then_some(0) };
        let view = cx.entity();
        let ways = segments(
            "sync-way",
            t("sync.tabs"),
            vec![t("sync.tabLocal"), t("sync.tabServer")],
            Some(usize::from(way == Way::Server)),
            move |at, _, cx| {
                view.update(cx, |this, cx| {
                    this.picked = Some([Way::Network, Way::Server][at]);
                    cx.notify();
                });
            },
        )
        .marked(used, t("sync.inUse"));
        let plain = own.open && !hub(cx).read(cx).lockable();
        let body = match way {
            Way::Network if linked => {
                notice("other-way", Icon::Info, t("local.serverInUse"), None, cx).into_any_element()
            }
            Way::Server if paired && !linked => {
                notice("other-way", Icon::Info, t("local.devicesInUse"), None, cx)
                    .into_any_element()
            }
            Way::Network => self.network(&own, cx),
            Way::Server => self.server.clone().into_any_element(),
        };
        controls::page("sync")
            .child(ways)
            .when(plain, |this| {
                this.child(
                    group().child(
                        press_row("unprotected", t("sync.unprotected"))
                            .on_press(|_, window, cx| open(Some(Section::Security), window, cx)),
                    ),
                )
            })
            .child(body)
            .into_any_element()
    }
}
