//! Networks: saved/discovered list with connect / category / priority actions.

use gtk4::prelude::*;
use gtk4::{
    Align, Box as GtkBox, Button, DropDown, Frame, Label, ListBox, ListBoxRow, Orientation,
    PolicyType, ScrolledWindow, SpinButton, Widget,
};
use smartlink_core::ConnectionCategory;
use smartlink_ipc::Request;
use uuid::Uuid;

use crate::bridge::{BridgeHandle, DaemonSnapshot};
use crate::format::{category_label, device_label};

const CATEGORIES: [ConnectionCategory; 5] = [
    ConnectionCategory::Unlimited,
    ConnectionCategory::Limited,
    ConnectionCategory::Preferred,
    ConnectionCategory::Backup,
    ConnectionCategory::Disabled,
];

pub struct NetworksPage {
    root: GtkBox,
    list: ListBox,
    status: Label,
    bridge: BridgeHandle,
}

impl NetworksPage {
    pub fn new(bridge: BridgeHandle) -> Self {
        let root = GtkBox::new(Orientation::Vertical, 10);
        root.set_margin_top(12);
        root.set_margin_bottom(12);
        root.set_margin_start(16);
        root.set_margin_end(16);

        let status = Label::new(Some("Networks"));
        status.set_halign(Align::Start);
        status.add_css_class("title-4");

        let list = ListBox::new();
        list.set_selection_mode(gtk4::SelectionMode::None);
        let scroll = ScrolledWindow::builder()
            .vexpand(true)
            .hexpand(true)
            .hscrollbar_policy(PolicyType::Automatic)
            .child(&list)
            .build();
        let frame = Frame::new(Some("Saved / discovered"));
        frame.set_child(Some(&scroll));

        root.append(&status);
        root.append(&frame);

        Self {
            root,
            list,
            status,
            bridge,
        }
    }

    pub fn widget(&self) -> &Widget {
        self.root.upcast_ref()
    }

    pub fn update(&self, snap: &DaemonSnapshot) {
        while let Some(child) = self.list.first_child() {
            self.list.remove(&child);
        }

        let networks = if !snap.networks.is_empty() {
            &snap.networks
        } else {
            &snap.status.available
        };

        self.status.set_text(&format!(
            "Networks ({}){}",
            networks.len(),
            if snap.connected {
                ""
            } else {
                " — daemon offline"
            }
        ));

        for n in networks {
            self.list.append(&self.build_row(n.id, &n.name, n));
        }
    }

    fn build_row(&self, id: Uuid, name: &str, n: &smartlink_core::ConnectionProfile) -> ListBoxRow {
        let row = ListBoxRow::new();
        let box_ = GtkBox::new(Orientation::Vertical, 6);
        box_.set_margin_top(8);
        box_.set_margin_bottom(8);
        box_.set_margin_start(10);
        box_.set_margin_end(10);

        let title = Label::new(Some(&format!(
            "{}{} · {} · {}",
            name,
            if n.is_active { " [active]" } else { "" },
            device_label(n.device_type),
            if n.is_saved { "saved" } else { "discovered" }
        )));
        title.set_halign(Align::Start);
        title.add_css_class("heading");

        let meta = Label::new(Some(&format!(
            "Category: {} · Priority: {}",
            category_label(n.category),
            n.priority
        )));
        meta.set_halign(Align::Start);
        meta.add_css_class("dim-label");

        let actions = GtkBox::new(Orientation::Horizontal, 8);

        let connect = Button::with_label("Connect");
        let bridge = self.bridge.clone();
        connect.connect_clicked(move |_| {
            bridge.request(Request::Connect { uuid: id });
        });

        let cat_dropdown = DropDown::from_strings(&[
            category_label(CATEGORIES[0]),
            category_label(CATEGORIES[1]),
            category_label(CATEGORIES[2]),
            category_label(CATEGORIES[3]),
            category_label(CATEGORIES[4]),
        ]);
        let selected = CATEGORIES
            .iter()
            .position(|c| *c == n.category)
            .unwrap_or(0) as u32;
        cat_dropdown.set_selected(selected);

        let set_cat = Button::with_label("Set category");
        let bridge = self.bridge.clone();
        let dropdown = cat_dropdown.clone();
        set_cat.connect_clicked(move |_| {
            let idx = dropdown.selected() as usize;
            if let Some(cat) = CATEGORIES.get(idx).copied() {
                bridge.request(Request::SetNetwork {
                    uuid: id,
                    category: Some(cat),
                    priority: None,
                });
            }
        });

        let priority = SpinButton::with_range(-1000.0, 1000.0, 1.0);
        priority.set_value(n.priority as f64);
        priority.set_digits(0);

        let set_pri = Button::with_label("Set priority");
        let bridge = self.bridge.clone();
        let spin = priority.clone();
        set_pri.connect_clicked(move |_| {
            bridge.request(Request::SetNetwork {
                uuid: id,
                category: None,
                priority: Some(spin.value() as i32),
            });
        });

        actions.append(&connect);
        actions.append(&Label::new(Some("Category")));
        actions.append(&cat_dropdown);
        actions.append(&set_cat);
        actions.append(&Label::new(Some("Priority")));
        actions.append(&priority);
        actions.append(&set_pri);

        box_.append(&title);
        box_.append(&meta);
        box_.append(&actions);
        row.set_child(Some(&box_));
        row
    }
}
