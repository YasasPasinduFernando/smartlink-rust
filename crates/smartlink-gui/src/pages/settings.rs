//! Settings: switching thresholds, probes, theme, dry-run / simulation display.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gtk4::prelude::*;
use gtk4::{
    Align, Box as GtkBox, Button, DropDown, Frame, Grid, Label, Orientation, SpinButton, Widget,
};
use smartlink_core::{AppConfig, ThemePreference};
use smartlink_ipc::Request;

use crate::bridge::{BridgeHandle, DaemonSnapshot};
use crate::format::theme_label;

const THEMES: [ThemePreference; 3] = [
    ThemePreference::Light,
    ThemePreference::Dark,
    ThemePreference::System,
];

pub struct SettingsPage {
    root: GtkBox,
    mode_label: Label,
    min_speed: SpinButton,
    preferred_speed: SpinButton,
    recovery_speed: SpinButton,
    cooldown: SpinButton,
    probe_interval: SpinButton,
    light_interval: SpinButton,
    capacity_interval: SpinButton,
    theme_dropdown: DropDown,
    save_btn: Button,
    bridge: BridgeHandle,
    suppress: Rc<Cell<bool>>,
    last_config: Rc<RefCell<AppConfig>>,
}

impl SettingsPage {
    pub fn new(bridge: BridgeHandle) -> Self {
        let root = GtkBox::new(Orientation::Vertical, 12);
        root.set_margin_top(12);
        root.set_margin_bottom(12);
        root.set_margin_start(16);
        root.set_margin_end(16);

        let mode_label = Label::new(Some("Mode: —"));
        mode_label.set_halign(Align::Start);
        mode_label.add_css_class("title-4");

        let grid = Grid::new();
        grid.set_column_spacing(16);
        grid.set_row_spacing(10);

        let min_speed = spin(0.5, 1000.0, 0.5, 7.0);
        let preferred_speed = spin(0.5, 1000.0, 0.5, 20.0);
        let recovery_speed = spin(0.5, 1000.0, 0.5, 10.0);
        let cooldown = spin(1.0, 600.0, 1.0, 30.0);
        let probe_interval = spin(1.0, 600.0, 1.0, 15.0);
        let light_interval = spin(1.0, 120.0, 1.0, 5.0);
        let capacity_interval = spin(10.0, 3600.0, 5.0, 120.0);

        let mut row = 0;
        attach_spin(&grid, row, "Min acceptable (Mbps)", &min_speed);
        row += 1;
        attach_spin(&grid, row, "Preferred target (Mbps)", &preferred_speed);
        row += 1;
        attach_spin(&grid, row, "Recovery threshold (Mbps)", &recovery_speed);
        row += 1;
        attach_spin(&grid, row, "Cooldown (seconds)", &cooldown);
        row += 1;
        attach_spin(&grid, row, "Probe interval (seconds)", &probe_interval);
        row += 1;
        attach_spin(
            &grid,
            row,
            "Lightweight check interval (s)",
            &light_interval,
        );
        row += 1;
        attach_spin(
            &grid,
            row,
            "Capacity sample interval (s)",
            &capacity_interval,
        );
        row += 1;

        let theme_labels = ["Light", "Dark", "System"];
        let theme_dropdown = DropDown::from_strings(&theme_labels);
        let theme_lbl = Label::new(Some("Theme"));
        theme_lbl.set_halign(Align::Start);
        theme_lbl.add_css_class("dim-label");
        grid.attach(&theme_lbl, 0, row, 1, 1);
        grid.attach(&theme_dropdown, 1, row, 1, 1);

        let frame = Frame::new(Some("Switching & monitoring"));
        frame.set_child(Some(&grid));

        let save_btn = Button::with_label("Apply settings");
        save_btn.add_css_class("suggested-action");
        save_btn.set_halign(Align::Start);

        let note = Label::new(Some(
            "Theme follows gtk-application-prefer-dark-theme / system color-scheme when set to System.",
        ));
        note.set_wrap(true);
        note.set_halign(Align::Start);
        note.add_css_class("dim-label");

        root.append(&mode_label);
        root.append(&frame);
        root.append(&save_btn);
        root.append(&note);

        let suppress = Rc::new(Cell::new(false));
        let last_config = Rc::new(RefCell::new(AppConfig::default()));

        let page = Self {
            root,
            mode_label,
            min_speed,
            preferred_speed,
            recovery_speed,
            cooldown,
            probe_interval,
            light_interval,
            capacity_interval,
            theme_dropdown,
            save_btn,
            bridge: bridge.clone(),
            suppress,
            last_config,
        };
        page.connect_save();
        page.connect_theme();
        page
    }

    fn connect_save(&self) {
        let bridge = self.bridge.clone();
        let last = self.last_config.clone();
        let min_speed = self.min_speed.clone();
        let preferred_speed = self.preferred_speed.clone();
        let recovery_speed = self.recovery_speed.clone();
        let cooldown = self.cooldown.clone();
        let probe_interval = self.probe_interval.clone();
        let light_interval = self.light_interval.clone();
        let capacity_interval = self.capacity_interval.clone();
        let theme_dropdown = self.theme_dropdown.clone();

        self.save_btn.connect_clicked(move |_| {
            let mut cfg = last.borrow().clone();
            cfg.switching.min_acceptable_mbps = min_speed.value();
            cfg.switching.preferred_target_mbps = preferred_speed.value();
            cfg.switching.recovery_threshold_mbps = recovery_speed.value();
            cfg.switching.cooldown_seconds = cooldown.value();
            cfg.monitoring.interval_seconds = probe_interval.value();
            cfg.monitoring.lightweight_check_interval_seconds = light_interval.value();
            cfg.monitoring.capacity_sample_interval_seconds = capacity_interval.value();
            let idx = theme_dropdown.selected() as usize;
            cfg.theme = THEMES.get(idx).copied().unwrap_or_default();
            apply_gtk_theme(cfg.theme);
            bridge.request(Request::ConfigSet { config: cfg });
        });
    }

    fn connect_theme(&self) {
        let suppress = self.suppress.clone();
        self.theme_dropdown.connect_selected_notify(move |dd| {
            if suppress.get() {
                return;
            }
            let idx = dd.selected() as usize;
            if let Some(t) = THEMES.get(idx).copied() {
                apply_gtk_theme(t);
            }
        });
    }

    pub fn widget(&self) -> &Widget {
        self.root.upcast_ref()
    }

    pub fn update(&self, snap: &DaemonSnapshot) {
        self.suppress.set(true);
        let cfg = &snap.config;
        *self.last_config.borrow_mut() = cfg.clone();

        let mode = format!(
            "Mode: {} · dry-run={} · simulation={} · theme={}",
            snap.doctor.mode,
            cfg.dry_run || snap.status.dry_run,
            cfg.simulation_mode || snap.status.simulation,
            theme_label(cfg.theme)
        );
        self.mode_label.set_text(&mode);

        self.min_speed.set_value(cfg.switching.min_acceptable_mbps);
        self.preferred_speed
            .set_value(cfg.switching.preferred_target_mbps);
        self.recovery_speed
            .set_value(cfg.switching.recovery_threshold_mbps);
        self.cooldown.set_value(cfg.switching.cooldown_seconds);
        self.probe_interval
            .set_value(cfg.monitoring.interval_seconds);
        self.light_interval
            .set_value(cfg.monitoring.lightweight_check_interval_seconds);
        self.capacity_interval
            .set_value(cfg.monitoring.capacity_sample_interval_seconds);

        let theme_idx = THEMES.iter().position(|t| *t == cfg.theme).unwrap_or(1) as u32;
        self.theme_dropdown.set_selected(theme_idx);
        apply_gtk_theme(cfg.theme);

        self.suppress.set(false);
    }
}

fn spin(min: f64, max: f64, step: f64, initial: f64) -> SpinButton {
    let s = SpinButton::with_range(min, max, step);
    s.set_digits(1);
    s.set_value(initial);
    s.set_hexpand(true);
    s
}

fn attach_spin(grid: &Grid, row: i32, title: &str, spin: &SpinButton) {
    let l = Label::new(Some(title));
    l.set_halign(Align::Start);
    l.add_css_class("dim-label");
    grid.attach(&l, 0, row, 1, 1);
    grid.attach(spin, 1, row, 1, 1);
}

/// Apply light/dark/system preference via GTK settings.
pub fn apply_gtk_theme(theme: ThemePreference) {
    let Some(settings) = gtk4::Settings::default() else {
        return;
    };
    match theme {
        ThemePreference::Light => {
            settings.set_gtk_application_prefer_dark_theme(false);
        }
        ThemePreference::Dark => {
            settings.set_gtk_application_prefer_dark_theme(true);
        }
        ThemePreference::System => {
            // Let GTK follow the desktop prefers-color-scheme when possible.
            // Resetting prefer-dark to the default (false) still allows
            // gtk-theme-name / portal color-scheme on modern desktops.
            if let Ok(schema) = std::env::var("GTK_THEME") {
                let _ = schema;
            }
            // Prefer dark when COLOR_SCHEME hints dark; otherwise light.
            let prefer_dark = std::env::var("GTK_THEME")
                .map(|t| t.to_ascii_lowercase().contains("dark"))
                .unwrap_or(false)
                || std::env::var("SMARTLINK_FORCE_DARK").is_ok();
            settings.set_gtk_application_prefer_dark_theme(prefer_dark);
        }
    }
}
