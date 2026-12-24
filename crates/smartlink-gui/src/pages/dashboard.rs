//! Dashboard: live status, toggles, networks preview, recent switches.

use std::cell::Cell;
use std::rc::Rc;

use gtk4::prelude::*;
use gtk4::{
    Align, Box as GtkBox, Button, Frame, Grid, Label, ListBox, ListBoxRow, Orientation, PolicyType,
    ScrolledWindow, Switch, Widget,
};
use smartlink_core::ConnectionCategory;
use smartlink_ipc::Request;
use uuid::Uuid;

use crate::bridge::{BridgeHandle, DaemonSnapshot};
use crate::format::{
    bytes_human, category_label, device_label, format_mbps, format_ms, signal_bars,
};

pub struct DashboardPage {
    root: GtkBox,
    daemon_badge: Label,
    active_name: Label,
    rate_down: Label,
    rate_up: Label,
    capacity: Label,
    latency: Label,
    signal: Label,
    auto_status: Label,
    data_prot: Label,
    remaining_5g: Label,
    health: Label,
    message: Label,
    networks_list: ListBox,
    events_list: ListBox,
    auto_switch: Switch,
    pause_switch: Switch,
    lock_switch: Switch,
    emergency_btn: Button,
    bridge: BridgeHandle,
    lock_uuid: Rc<Cell<Option<Uuid>>>,
    suppress_toggles: Rc<Cell<bool>>,
}

impl DashboardPage {
    pub fn new(bridge: BridgeHandle) -> Self {
        let root = GtkBox::new(Orientation::Vertical, 12);
        root.set_margin_top(12);
        root.set_margin_bottom(12);
        root.set_margin_start(16);
        root.set_margin_end(16);

        let daemon_badge = Label::new(Some("Daemon: unknown"));
        daemon_badge.add_css_class("title-4");
        daemon_badge.set_halign(Align::Start);

        let grid = Grid::new();
        grid.set_column_spacing(18);
        grid.set_row_spacing(8);
        grid.set_hexpand(true);

        let active_name = metric_label("—");
        let rate_down = metric_label("—");
        let rate_up = metric_label("—");
        let capacity = metric_label("—");
        let latency = metric_label("—");
        let signal = metric_label("—");
        let auto_status = metric_label("—");
        let data_prot = metric_label("—");
        let remaining_5g = metric_label("—");
        let health = metric_label("—");

        let mut row = 0;
        add_metric(&grid, row, "Active connection", &active_name);
        row += 1;
        add_metric(&grid, row, "Download rate", &rate_down);
        row += 1;
        add_metric(&grid, row, "Upload rate", &rate_up);
        row += 1;
        add_metric(&grid, row, "Capacity estimate", &capacity);
        row += 1;
        add_metric(&grid, row, "Latency", &latency);
        row += 1;
        add_metric(&grid, row, "Signal", &signal);
        row += 1;
        add_metric(&grid, row, "Auto-switch", &auto_status);
        row += 1;
        add_metric(&grid, row, "Data protection", &data_prot);
        row += 1;
        add_metric(&grid, row, "Remaining 5G data", &remaining_5g);
        row += 1;
        add_metric(&grid, row, "Health", &health);

        let status_frame = Frame::new(Some("Connection"));
        status_frame.set_child(Some(&grid));

        // Toggles
        let toggles = GtkBox::new(Orientation::Horizontal, 16);
        toggles.set_halign(Align::Start);

        let auto_switch = Switch::new();
        let pause_switch = Switch::new();
        let lock_switch = Switch::new();
        let emergency_btn = Button::with_label("Emergency 5G");
        emergency_btn.add_css_class("destructive-action");

        toggles.append(&labeled_switch("Auto mode", &auto_switch));
        toggles.append(&labeled_switch("Pause", &pause_switch));
        toggles.append(&labeled_switch("Lock active", &lock_switch));
        toggles.append(&emergency_btn);

        let message = Label::new(None);
        message.set_halign(Align::Start);
        message.set_wrap(true);
        message.add_css_class("dim-label");

        let networks_list = ListBox::new();
        networks_list.set_selection_mode(gtk4::SelectionMode::None);
        let net_scroll = ScrolledWindow::builder()
            .vexpand(true)
            .hexpand(true)
            .min_content_height(120)
            .hscrollbar_policy(PolicyType::Never)
            .child(&networks_list)
            .build();
        let net_frame = Frame::new(Some("Available networks"));
        net_frame.set_child(Some(&net_scroll));

        let events_list = ListBox::new();
        events_list.set_selection_mode(gtk4::SelectionMode::None);
        let ev_scroll = ScrolledWindow::builder()
            .vexpand(true)
            .hexpand(true)
            .min_content_height(100)
            .hscrollbar_policy(PolicyType::Never)
            .child(&events_list)
            .build();
        let ev_frame = Frame::new(Some("Recent switch events"));
        ev_frame.set_child(Some(&ev_scroll));

        root.append(&daemon_badge);
        root.append(&status_frame);
        root.append(&toggles);
        root.append(&message);
        root.append(&net_frame);
        root.append(&ev_frame);

        let lock_uuid = Rc::new(Cell::new(None));
        let suppress_toggles = Rc::new(Cell::new(false));

        let page = Self {
            root,
            daemon_badge,
            active_name,
            rate_down,
            rate_up,
            capacity,
            latency,
            signal,
            auto_status,
            data_prot,
            remaining_5g,
            health,
            message,
            networks_list,
            events_list,
            auto_switch,
            pause_switch,
            lock_switch,
            emergency_btn,
            bridge: bridge.clone(),
            lock_uuid,
            suppress_toggles,
        };

        page.connect_controls();
        page
    }

    fn connect_controls(&self) {
        let suppress = self.suppress_toggles.clone();
        let bridge = self.bridge.clone();
        self.auto_switch.connect_state_set(move |sw, state| {
            if suppress.get() {
                sw.set_state(state);
                return glib::Propagation::Stop;
            }
            if state {
                bridge.request(Request::AutoEnable);
            } else {
                bridge.request(Request::AutoDisable);
            }
            sw.set_state(state);
            glib::Propagation::Stop
        });

        let suppress = self.suppress_toggles.clone();
        let bridge = self.bridge.clone();
        self.pause_switch.connect_state_set(move |sw, state| {
            if suppress.get() {
                sw.set_state(state);
                return glib::Propagation::Stop;
            }
            if state {
                bridge.request(Request::Pause);
            } else {
                bridge.request(Request::Resume);
            }
            sw.set_state(state);
            glib::Propagation::Stop
        });

        let suppress = self.suppress_toggles.clone();
        let bridge = self.bridge.clone();
        let lock_uuid = self.lock_uuid.clone();
        self.lock_switch.connect_state_set(move |sw, state| {
            if suppress.get() {
                sw.set_state(state);
                return glib::Propagation::Stop;
            }
            if state {
                if let Some(id) = lock_uuid.get() {
                    bridge.request(Request::Lock { uuid: Some(id) });
                    sw.set_state(true);
                } else {
                    sw.set_state(false);
                }
            } else {
                bridge.request(Request::Lock { uuid: None });
                sw.set_state(false);
            }
            glib::Propagation::Stop
        });

        let bridge = self.bridge.clone();
        self.emergency_btn.connect_clicked(move |_| {
            bridge.request(Request::Emergency5g);
        });
    }

    pub fn widget(&self) -> &Widget {
        self.root.upcast_ref()
    }

    pub fn update(&mut self, snap: &DaemonSnapshot) {
        self.suppress_toggles.set(true);

        if snap.connected {
            self.daemon_badge.set_text("Daemon: connected");
            self.daemon_badge.remove_css_class("error");
        } else {
            let msg = snap
                .error
                .as_deref()
                .unwrap_or("not running — start smartlink-daemon");
            self.daemon_badge
                .set_text(&format!("Daemon: disconnected ({msg})"));
            self.daemon_badge.add_css_class("error");
        }

        let st = &snap.status;
        let active = st.active_connection.as_ref();
        self.active_name.set_text(
            active
                .map(|c| c.name.as_str())
                .unwrap_or("No active connection"),
        );

        let m = st.latest_measurement.as_ref();
        self.rate_down
            .set_text(&format_mbps(m.and_then(|x| x.download_mbps)));
        self.rate_up
            .set_text(&format_mbps(m.and_then(|x| x.upload_mbps)));
        let cap = m.and_then(|x| {
            if x.is_capacity_estimate {
                x.download_mbps
            } else {
                None
            }
        });
        self.capacity.set_text(&if cap.is_some() {
            format_mbps(cap)
        } else {
            m.map(|x| {
                if x.is_capacity_estimate {
                    format_mbps(x.download_mbps)
                } else {
                    "idle / rate sample".into()
                }
            })
            .unwrap_or_else(|| "—".into())
        });
        self.latency
            .set_text(&format_ms(m.and_then(|x| x.latency_ms)));
        let sig = m
            .and_then(|x| x.signal_strength)
            .or_else(|| active.and_then(|c| c.signal_strength));
        self.signal.set_text(&format!(
            "{} {}",
            signal_bars(sig),
            sig.map(|s| format!("{s}%")).unwrap_or_else(|| "—".into())
        ));

        let auto = if st.auto_switch_paused {
            "Paused"
        } else if st.auto_switch_enabled {
            "Enabled"
        } else {
            "Disabled"
        };
        self.auto_status.set_text(auto);

        let prot = if st
            .available
            .iter()
            .any(|c| c.category == ConnectionCategory::Limited)
        {
            "Limited links protected"
        } else {
            "No limited links"
        };
        self.data_prot.set_text(prot);

        self.remaining_5g
            .set_text(&remaining_5g_text(snap, active.map(|c| c.id)));
        self.health.set_text(&health_text(snap));
        self.message.set_text(&st.message);

        // Sync switches without firing commands.
        self.auto_switch.set_active(st.auto_switch_enabled);
        self.auto_switch.set_state(st.auto_switch_enabled);
        self.pause_switch.set_active(st.auto_switch_paused);
        self.pause_switch.set_state(st.auto_switch_paused);
        let locked = st.locked_connection_id.is_some();
        self.lock_switch.set_active(locked);
        self.lock_switch.set_state(locked);
        self.lock_uuid
            .set(active.map(|c| c.id).or(st.locked_connection_id));

        // Networks list
        while let Some(child) = self.networks_list.first_child() {
            self.networks_list.remove(&child);
        }
        let list = if st.available.is_empty() {
            &snap.networks
        } else {
            &st.available
        };
        for n in list.iter().take(12) {
            let row = ListBoxRow::new();
            let line = Label::new(Some(&format!(
                "{} · {} · {} · pri {}{}",
                n.name,
                device_label(n.device_type),
                category_label(n.category),
                n.priority,
                if n.is_active { " · ACTIVE" } else { "" }
            )));
            line.set_halign(Align::Start);
            line.set_margin_start(8);
            line.set_margin_end(8);
            line.set_margin_top(4);
            line.set_margin_bottom(4);
            row.set_child(Some(&line));
            self.networks_list.append(&row);
        }

        while let Some(child) = self.events_list.first_child() {
            self.events_list.remove(&child);
        }
        for ev in snap.history.iter().rev().take(8) {
            let row = ListBoxRow::new();
            let ok = if ev.success { "ok" } else { "fail" };
            let line = Label::new(Some(&format!(
                "{} · {:?} · {}{}",
                ev.timestamp.format("%H:%M:%S"),
                ev.reason,
                ok,
                if ev.dry_run { " · dry-run" } else { "" }
            )));
            line.set_halign(Align::Start);
            line.set_margin_start(8);
            line.set_margin_end(8);
            line.set_margin_top(4);
            line.set_margin_bottom(4);
            row.set_child(Some(&line));
            self.events_list.append(&row);
        }

        self.suppress_toggles.set(false);
    }
}

fn remaining_5g_text(snap: &DaemonSnapshot, _active: Option<Uuid>) -> String {
    // Prefer limited profile budget if present.
    if let Some(limited) = snap
        .networks
        .iter()
        .chain(snap.status.available.iter())
        .find(|c| c.category == ConnectionCategory::Limited)
    {
        if let Some(limit) = limited.monthly_data_limit_bytes {
            // Usage JSON may have daily entries; show limit as remaining hint.
            let used = snap
                .usage
                .get("daily")
                .and_then(|d| d.as_array())
                .and_then(|arr| {
                    arr.iter().find(|e| {
                        e.get("connection_id")
                            .and_then(|v| v.as_str())
                            .and_then(|s| Uuid::parse_str(s).ok())
                            == Some(limited.id)
                    })
                })
                .map(|e| {
                    e.get("rx_bytes").and_then(|v| v.as_u64()).unwrap_or(0)
                        + e.get("tx_bytes").and_then(|v| v.as_u64()).unwrap_or(0)
                })
                .unwrap_or(0);
            let rem = limit.saturating_sub(used);
            return format!("{} of {}", bytes_human(rem), bytes_human(limit));
        }
        if let Some(sim) = snap.usage.get("simulation").and_then(|v| v.as_array()) {
            if let Some(entry) = sim.iter().find(|e| {
                e.get("key")
                    .and_then(|k| k.as_str())
                    .is_some_and(|k| k.contains("5g") || k.contains("LIMITED"))
            }) {
                let used = entry
                    .get("consumed_bytes")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(0);
                return format!("{} used (sim)", bytes_human(used));
            }
        }
        return "Limited link (no budget figure)".into();
    }
    "—".into()
}

fn health_text(snap: &DaemonSnapshot) -> String {
    if !snap.connected {
        return "Daemon unreachable".into();
    }
    if snap.doctor.healthy() {
        format!("OK · {}", snap.doctor.mode)
    } else if !snap.doctor.issues.is_empty() {
        format!("Issues: {}", snap.doctor.issues.join("; "))
    } else {
        format!("Mode: {}", snap.doctor.mode)
    }
}

fn metric_label(initial: &str) -> Label {
    let l = Label::new(Some(initial));
    l.set_halign(Align::Start);
    l.set_selectable(true);
    l.add_css_class("heading");
    l
}

fn add_metric(grid: &Grid, row: i32, title: &str, value: &Label) {
    let t = Label::new(Some(title));
    t.set_halign(Align::Start);
    t.add_css_class("dim-label");
    grid.attach(&t, 0, row, 1, 1);
    grid.attach(value, 1, row, 1, 1);
}

fn labeled_switch(title: &str, sw: &Switch) -> GtkBox {
    let b = GtkBox::new(Orientation::Horizontal, 8);
    let l = Label::new(Some(title));
    b.append(&l);
    b.append(sw);
    b.set_valign(Align::Center);
    b
}
