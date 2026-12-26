//! Main application window: HeaderBar + Stack pages + IPC polling.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::mpsc::Receiver;
use std::time::Duration;

use gtk4::prelude::*;
use gtk4::{
    Application, ApplicationWindow, Box as GtkBox, HeaderBar, Label, Orientation, Stack,
    StackSwitcher,
};
use tracing::info;

use crate::bridge::{self, BridgeHandle, DaemonSnapshot, GuiUpdate};
use crate::pages::{AnalyticsPage, DashboardPage, NetworksPage, SettingsPage};
use crate::tray::{self, TrayQuitFlag};

struct UiState {
    bridge: BridgeHandle,
    dashboard: DashboardPage,
    networks: NetworksPage,
    analytics: AnalyticsPage,
    settings: SettingsPage,
    status_label: Label,
    feedback: Label,
    updates: Receiver<GuiUpdate>,
    tray_quit: TrayQuitFlag,
}

pub fn build_ui(app: &Application) {
    let (bridge, updates) = bridge::spawn_bridge();
    let tray_quit = TrayQuitFlag::new();
    let _tray = tray::try_spawn_tray(tray_quit.clone());

    let window = ApplicationWindow::builder()
        .application(app)
        .title("SmartLink")
        .default_width(920)
        .default_height(680)
        .build();

    // Closing the window exits the GUI only — daemon is independent.
    window.set_hide_on_close(false);

    let header = HeaderBar::new();
    let stack = Stack::new();
    stack.set_transition_type(gtk4::StackTransitionType::SlideLeftRight);
    stack.set_vexpand(true);
    stack.set_hexpand(true);

    let switcher = StackSwitcher::new();
    switcher.set_stack(Some(&stack));
    header.set_title_widget(Some(&switcher));

    let status_label = Label::new(Some("Starting…"));
    status_label.add_css_class("dim-label");
    header.pack_end(&status_label);

    let dashboard = DashboardPage::new(bridge.clone());
    let networks = NetworksPage::new(bridge.clone());
    let analytics = AnalyticsPage::new();
    let settings = SettingsPage::new(bridge.clone());

    stack.add_titled(dashboard.widget(), Some("dashboard"), "Dashboard");
    stack.add_titled(networks.widget(), Some("networks"), "Networks");
    stack.add_titled(analytics.widget(), Some("analytics"), "Analytics");
    stack.add_titled(settings.widget(), Some("settings"), "Settings");

    if let Ok(page) = std::env::var("SMARTLINK_INITIAL_PAGE") {
        if matches!(
            page.as_str(),
            "dashboard" | "networks" | "analytics" | "settings"
        ) {
            stack.set_visible_child_name(&page);
        }
    }

    let feedback = Label::new(None);
    feedback.set_halign(gtk4::Align::Start);
    feedback.set_margin_start(16);
    feedback.set_margin_end(16);
    feedback.set_margin_bottom(8);
    feedback.set_wrap(true);
    feedback.add_css_class("dim-label");

    let vbox = GtkBox::new(Orientation::Vertical, 0);
    vbox.append(&header);
    vbox.append(&stack);
    vbox.append(&feedback);
    window.set_child(Some(&vbox));

    let state = Rc::new(RefCell::new(UiState {
        bridge: bridge.clone(),
        dashboard,
        networks,
        analytics,
        settings,
        status_label,
        feedback,
        updates,
        tray_quit: tray_quit.clone(),
    }));

    // Initial refresh + 2s poll — keep UI responsive; work is on the IPC thread.
    bridge.refresh();
    {
        let state = state.clone();
        let app_weak = app.downgrade();
        glib::timeout_add_local(Duration::from_secs(2), move || {
            if state.borrow().tray_quit.is_set() {
                if let Some(app) = app_weak.upgrade() {
                    app.quit();
                }
                return glib::ControlFlow::Break;
            }
            drain_and_apply(&state);
            state.borrow().bridge.refresh();
            glib::ControlFlow::Continue
        });
    }

    // Faster drain so action results feel snappy.
    {
        let state = state.clone();
        glib::timeout_add_local(Duration::from_millis(200), move || {
            drain_and_apply(&state);
            glib::ControlFlow::Continue
        });
    }

    window.connect_close_request(move |_| {
        info!("GUI window closed — daemon left running");
        bridge.quit();
        tray_quit.request_quit();
        glib::Propagation::Proceed
    });

    window.present();
}

fn drain_and_apply(state: &Rc<RefCell<UiState>>) {
    let updates = {
        let st = state.borrow();
        bridge::drain_updates(&st.updates)
    };
    for upd in updates {
        match upd {
            GuiUpdate::Snapshot(snap) => apply_snapshot(state, &snap),
            GuiUpdate::ActionResult { ok, message } => {
                let st = state.borrow();
                if ok {
                    st.feedback.set_text(&message);
                } else {
                    st.feedback.set_text(&format!("Error: {message}"));
                }
            }
        }
    }
}

fn apply_snapshot(state: &Rc<RefCell<UiState>>, snap: &DaemonSnapshot) {
    let mut st = state.borrow_mut();
    if snap.connected {
        let name = snap
            .status
            .active_connection
            .as_ref()
            .map(|c| c.name.as_str())
            .unwrap_or("idle");
        st.status_label.set_text(&format!("● {name}"));
    } else {
        st.status_label.set_text("○ daemon offline");
    }
    st.dashboard.update(snap);
    st.networks.update(snap);
    st.analytics.update(snap);
    st.settings.update(snap);
}
