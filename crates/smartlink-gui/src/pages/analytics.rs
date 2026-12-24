//! Analytics: simple DrawingArea charts for usage and switch history.

use std::cell::RefCell;
use std::rc::Rc;

use gtk4::prelude::*;
use gtk4::{Align, Box as GtkBox, DrawingArea, Frame, Label, Orientation, Widget};
use smartlink_core::SwitchEvent;

use crate::bridge::DaemonSnapshot;
use crate::charts::{downsample_f64, switch_success_series};
use crate::format::bytes_human;

#[derive(Clone, Default)]
struct ChartState {
    usage: Vec<f64>,
    switches: Vec<f64>,
}

pub struct AnalyticsPage {
    root: GtkBox,
    usage_label: Label,
    history_label: Label,
    usage_area: DrawingArea,
    switch_area: DrawingArea,
    state: Rc<RefCell<ChartState>>,
}

impl AnalyticsPage {
    pub fn new() -> Self {
        let root = GtkBox::new(Orientation::Vertical, 12);
        root.set_margin_top(12);
        root.set_margin_bottom(12);
        root.set_margin_start(16);
        root.set_margin_end(16);

        let usage_label = Label::new(Some("Daily usage"));
        usage_label.set_halign(Align::Start);
        usage_label.add_css_class("title-4");

        let history_label = Label::new(Some("Switch history"));
        history_label.set_halign(Align::Start);
        history_label.add_css_class("title-4");

        let state = Rc::new(RefCell::new(ChartState::default()));

        let usage_area = DrawingArea::new();
        usage_area.set_content_width(480);
        usage_area.set_content_height(160);
        usage_area.set_hexpand(true);
        {
            let state = state.clone();
            usage_area.set_draw_func(move |_area, cr, w, h| {
                draw_line_chart(cr, w, h, &state.borrow().usage, 0.2, 0.55, 0.9);
            });
        }

        let switch_area = DrawingArea::new();
        switch_area.set_content_width(480);
        switch_area.set_content_height(120);
        switch_area.set_hexpand(true);
        {
            let state = state.clone();
            switch_area.set_draw_func(move |_area, cr, w, h| {
                draw_bar_chart(cr, w, h, &state.borrow().switches);
            });
        }

        let usage_frame = Frame::new(Some("Daily usage (downsampled)"));
        usage_frame.set_child(Some(&usage_area));
        let switch_frame = Frame::new(Some("Switch success (1 = ok)"));
        switch_frame.set_child(Some(&switch_area));

        root.append(&usage_label);
        root.append(&usage_frame);
        root.append(&history_label);
        root.append(&switch_frame);

        Self {
            root,
            usage_label,
            history_label,
            usage_area,
            switch_area,
            state,
        }
    }

    pub fn widget(&self) -> &Widget {
        self.root.upcast_ref()
    }

    pub fn update(&self, snap: &DaemonSnapshot) {
        let usage_vals = usage_points(&snap.usage);
        let total: u64 = usage_vals.iter().map(|v| *v as u64).sum();
        self.usage_label
            .set_text(&format!("Daily usage · total ~{}", bytes_human(total)));

        let successes: Vec<bool> = snap
            .history
            .iter()
            .map(|e: &SwitchEvent| e.success)
            .collect();
        self.history_label
            .set_text(&format!("Switch history · {} events", snap.history.len()));

        {
            let mut st = self.state.borrow_mut();
            st.usage = downsample_f64(&usage_vals, 48);
            st.switches = switch_success_series(&successes, 48);
        }
        self.usage_area.queue_draw();
        self.switch_area.queue_draw();
    }
}

impl Default for AnalyticsPage {
    fn default() -> Self {
        Self::new()
    }
}

fn usage_points(usage: &serde_json::Value) -> Vec<f64> {
    if let Some(arr) = usage.get("daily").and_then(|v| v.as_array()) {
        return arr
            .iter()
            .map(|e| {
                let rx = e.get("rx_bytes").and_then(|v| v.as_u64()).unwrap_or(0);
                let tx = e.get("tx_bytes").and_then(|v| v.as_u64()).unwrap_or(0);
                (rx + tx) as f64
            })
            .collect();
    }
    if let Some(arr) = usage.get("simulation").and_then(|v| v.as_array()) {
        return arr
            .iter()
            .map(|e| {
                e.get("consumed_bytes")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(0) as f64
            })
            .collect();
    }
    Vec::new()
}

fn draw_line_chart(
    cr: &gtk4::cairo::Context,
    w: i32,
    h: i32,
    values: &[f64],
    r: f64,
    g: f64,
    b: f64,
) {
    // Simple vector chart — no animation.
    let width = w as f64;
    let height = h as f64;
    cr.set_source_rgb(0.12, 0.12, 0.14);
    cr.rectangle(0.0, 0.0, width, height);
    let _ = cr.fill();

    if values.is_empty() {
        // Empty chart — keep the panel dark; label above DrawingArea explains state.
        return;
    }

    let max_v = values.iter().cloned().fold(1.0_f64, f64::max).max(1.0);
    let pad = 8.0;
    let plot_w = (width - 2.0 * pad).max(1.0);
    let plot_h = (height - 2.0 * pad).max(1.0);

    cr.set_source_rgb(r, g, b);
    cr.set_line_width(2.0);
    for (i, v) in values.iter().enumerate() {
        let x = pad + (i as f64 / (values.len().saturating_sub(1).max(1) as f64)) * plot_w;
        let y = pad + plot_h * (1.0 - (v / max_v));
        if i == 0 {
            cr.move_to(x, y);
        } else {
            cr.line_to(x, y);
        }
    }
    let _ = cr.stroke();
}

fn draw_bar_chart(cr: &gtk4::cairo::Context, w: i32, h: i32, values: &[f64]) {
    let width = w as f64;
    let height = h as f64;
    cr.set_source_rgb(0.12, 0.12, 0.14);
    cr.rectangle(0.0, 0.0, width, height);
    let _ = cr.fill();

    if values.is_empty() {
        return;
    }

    let pad = 8.0;
    let n = values.len() as f64;
    let bar_w = ((width - 2.0 * pad) / n).max(2.0) * 0.7;
    let gap = ((width - 2.0 * pad) / n).max(2.0);
    let plot_h = (height - 2.0 * pad).max(1.0);

    for (i, v) in values.iter().enumerate() {
        let x = pad + i as f64 * gap;
        let bh = plot_h * v.clamp(0.0, 1.0);
        let y = pad + plot_h - bh;
        if *v >= 0.5 {
            cr.set_source_rgb(0.3, 0.75, 0.4);
        } else {
            cr.set_source_rgb(0.85, 0.35, 0.3);
        }
        cr.rectangle(x, y, bar_w, bh.max(1.0));
        let _ = cr.fill();
    }
}
