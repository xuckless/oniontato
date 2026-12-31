//! The devices signed in to this account, and adding one.

use oniontato_client_core::{AccountId, action::OrgAction};
use oniontato_ui_kit::{empty_state, note, section_label, text::date};
use parallax::{
    gpui::ClipboardItem,
    prelude::*,
    widgets::{Space, Text, generic::Button},
};

use super::{LinkingPage, account, confirmed_button, follow, linking::picture, page};

pub struct DevicesPage {
    account: AccountId,
    linking: Entity<LinkingPage>,
    _state: Subscription,
}

impl DevicesPage {
    pub fn new(account: AccountId, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let linking = cx.new(|cx| LinkingPage::new(account, window, cx));
        Self {
            account,
            linking,
            _state: follow(window, cx),
        }
    }
}

impl Render for DevicesPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(account) = account(self.account, cx) else {
            return empty_state(
                "Devices",
                "This org is no longer on this device.",
                window,
                cx,
            )
            .into_any_element();
        };
        let mut body: Vec<AnyElement> = account
            .devices
            .iter()
            .map(|device| {
                let revoke = (!device.current).then(|| {
                    confirmed_button(
                        SharedString::from(format!("revoke-{:?}", device.id)),
                        "Revoke",
                        format!("Revoke {}?", device.name),
                        account.id,
                        OrgAction::RevokeDevice(device.id.clone()),
                    )
                });
                let seen = match (device.pending, device.current) {
                    (true, _) => "Waiting for an admin to approve".to_owned(),
                    (false, true) => "This device".to_owned(),
                    (false, false) => format!("Last seen {}", date(device.last_seen_at)),
                };
                let kit = match device.recovery {
                    true => " · came with a recovery kit",
                    false => "",
                };
                div()
                    .flex()
                    .items_center()
                    .gap(Space::Related.px(window, cx))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(Text::body(device.name.clone()))
                            .child(note(format!(
                                "Added {} · {seen}{kit}",
                                date(device.created_at)
                            ))),
                    )
                    .children(revoke)
                    .into_any_element()
            })
            .collect();
        if body.is_empty() {
            body.push(Text::muted("The list isn't loaded yet.").into_any_element());
        }
        body.push(self.linking.clone().into_any_element());
        if !account.own_link.is_empty() {
            let copy = account.own_link.clone();
            body.push(
                section_label("This org's link, for your own devices", window, cx)
                    .into_any_element(),
            );
            body.push(
                note("On the new device, paste it and choose “Link to my account”. It holds no invite.")
                    .into_any_element(),
            );
            body.extend(picture(&account.own_link));
            body.extend([
                Text::mono(account.own_link.clone()).into_any_element(),
                Button::new("copy-own-link", "Copy link")
                    .on_click(move |_, _, cx| {
                        cx.write_clipboard(
                            parallax::gpui::ClipboardKind::Standard,
                            ClipboardItem::new_string(copy.clone()),
                        )
                    })
                    .into_any_element(),
            ]);
        }
        page("Devices", body, window, cx)
    }
}
