// SPDX-License-Identifier: AGPL-3.0-or-later

//! A newer version is out: a card above the messages, with the button that
//! downloads it and then installs it. "Later" offers to wait for the next
//! start or to skip this version, the cross skips it at once.

use gpui_kit::component::progress::Progress;
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::{
    AnyElement, Context, Entity, FontWeight, KeyDownEvent, Role, ScrollHandle, TestSupportExt as _,
    Window, div, point, prelude::*, px,
};

use super::{Updates, updates, words};
use crate::icons::{Icon, icon};
use crate::knot::knot;
use crate::look::{s, scaled, skin};
use crate::menus::{self, row};
use crate::text::{fill, french, t};
use crate::ui::{button, icon_button, placed, ringed};

pub struct Card {
    updates: Entity<Updates>,
    /// The list of changes shows.
    unfolded: bool,
    scroll: ScrollHandle,
}

impl Card {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let updates = updates(cx);
        cx.observe(&updates, |_, _, cx| cx.notify()).detach();
        Self {
            updates,
            unfolded: false,
            scroll: ScrollHandle::new(),
        }
    }

    /// The changes, in English as every release writes them.
    fn changes(&self, changes: &str, cx: &mut Context<Self>) -> [Option<AnyElement>; 2] {
        let look = skin(cx).clone();
        let unfolded = self.unfolded;
        let fold = div()
            .id("update-changes")
            .test_support()
            .role(Role::Button)
            .aria_label(t("appUpdate.changes"))
            .aria_expanded(unfolded)
            .tab_index(0)
            .flex()
            .items_center()
            .gap(s(4.))
            .h(s(28.))
            .rounded(s(4.))
            .border_1()
            .border_color(gpui_kit::transparent_black())
            .cursor_pointer()
            .text_size(s(13.))
            .text_color(look.link)
            .on_click(cx.listener(|this, _, _, cx| {
                this.unfolded = !this.unfolded;
                cx.notify();
            }))
            .child(t("appUpdate.changes"))
            .child(icon(if unfolded { Icon::Up } else { Icon::Down }, s(14.)));
        let fold = div().flex().child(ringed(fold, cx)).into_any_element();
        let line = scaled(19., cx);
        let list = unfolded.then(|| {
            let scroll = self.scroll.clone();
            div()
                .id("update-notes")
                .test_support()
                .role(Role::Group)
                .aria_label(t("appUpdate.changes"))
                .tab_index(0)
                .max_h(line * 9.)
                .rounded(s(4.))
                .border_1()
                .border_color(gpui_kit::transparent_black())
                .focus_visible(|this| this.border_color(look.accent))
                .bg(look.hover)
                .px(s(12.))
                .py(s(8.))
                .text_size(s(13.))
                .text_color(look.muted)
                .track_scroll(&self.scroll)
                .overflow_y_scroll()
                .on_key_down(move |event: &KeyDownEvent, window, cx| {
                    let by = match event.keystroke.key.as_str() {
                        "up" => line,
                        "down" => -line,
                        "pageup" => line * 8.,
                        "pagedown" => -line * 8.,
                        _ => return,
                    };
                    let at = scroll.offset();
                    let least = -scroll.max_offset().y;
                    scroll.set_offset(point(at.x, (at.y + by).max(least).min(px(0.))));
                    cx.stop_propagation();
                    window.refresh();
                })
                .when(french(), |this| {
                    this.child(
                        div()
                            .pb(s(4.))
                            .text_size(s(12.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(t("appUpdate.message.inEnglish")),
                    )
                })
                .children(changes.lines().map(|line| div().child(line.to_owned())))
                .vertical_scrollbar(&self.scroll)
                .into_any_element()
        });
        [Some(fold), list]
    }
}

impl Render for Card {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let updates = self.updates.read(cx);
        let Some(ready) = updates.ready.clone().filter(|_| updates.offered(cx)) else {
            return div().into_any_element();
        };
        let look = skin(cx).clone();
        let (stands, (says, can)) = (updates.stands(), updates.button());
        let (progress, error) = (updates.progress, updates.error.clone());
        let title = fill("appUpdate.cardTitle", &[("version", &ready.version)]);
        // a critical fix cannot be skipped, it only waits
        let cross = t(if ready.critical {
            "appUpdate.later"
        } else {
            "appUpdate.skip"
        });
        let head = div()
            .flex()
            .items_center()
            .gap(s(12.))
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(s(44.))
                    .rounded(s(8.))
                    .bg(look.accent.opacity(0.14))
                    .child(knot(format!("update-{}", ready.version), 32.).ties()),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .text_size(s(16.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(title.clone()),
                    )
                    .child(div().text_size(s(13.)).text_color(look.muted).child(stands)),
            )
            .child(
                div().self_start().child(
                    icon_button("close-update", Icon::Close, cross)
                        .small(24., 14.)
                        .on_press(cx.listener(|this, _, _, cx| {
                            this.updates.update(cx, Updates::skip);
                        })),
                ),
            );
        let about = ready.about();
        let changes = if ready.changes().is_empty() {
            [None, None]
        } else {
            self.changes(ready.changes(), cx)
        };
        let far = progress.map(|now| {
            #[expect(clippy::cast_precision_loss, reason = "a bar is some pixels long")]
            let part = now.1.map(|total| now.0 as f32 / total.max(1) as f32 * 100.);
            let said = words::far(now);
            div()
                .id("update-progress")
                .test_support()
                .role(Role::Status)
                .aria_label(said.clone())
                .flex()
                .flex_col()
                .gap(s(4.))
                .text_size(s(13.))
                .text_color(look.muted)
                .child(
                    Progress::new("update-bar")
                        .value(part.unwrap_or_default())
                        .loading(part.is_none())
                        .h(s(6.))
                        .accessibility_label(title.clone()),
                )
                .child(said)
        });
        let (place, under) = placed(div().id("update-later-place").test_support());
        let critical = ready.critical;
        let own = self.updates.clone();
        let later = button("update-later", t("appUpdate.later")).on_press(move |_, window, cx| {
            if critical {
                return own.update(cx, Updates::wait);
            }
            let (wait, skip) = (own.clone(), own.clone());
            let rows = vec![
                row(t("appUpdate.laterStart"), move |_, cx| {
                    wait.update(cx, Updates::wait);
                })
                .into(),
                row(t("appUpdate.skip"), move |_, cx| {
                    skip.update(cx, Updates::skip);
                })
                .icon(Icon::Close)
                .into(),
            ];
            menus::open_under("update-later", place.get(), rows, window, cx);
        });
        let go = button("update-go", says)
            .primary()
            .disabled(!can)
            .on_press(cx.listener(|this, _, _, cx| {
                this.updates.update(cx, Updates::press);
            }));
        div()
            .id("update")
            .test_support()
            .role(Role::Group)
            .aria_label(title)
            .occlude()
            .flex()
            .flex_col()
            .gap(s(12.))
            .p(s(12.))
            .rounded(s(8.))
            .border_1()
            .border_color(look.edge)
            .bg(look.raised)
            .shadow_md()
            .child(head)
            .when(!about.is_empty(), |this| {
                this.child(div().text_size(s(13.)).child(about))
            })
            .children(changes.into_iter().flatten())
            .children(far)
            .children(error.map(|error| {
                div()
                    .id("update-error")
                    .test_support()
                    .role(Role::Alert)
                    .aria_label(error.said())
                    .text_size(s(13.))
                    .text_color(look.danger)
                    .child(error.said())
            }))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .justify_end()
                    .gap(s(8.))
                    .child(go)
                    .child(under.child(later)),
            )
            .into_any_element()
    }
}
