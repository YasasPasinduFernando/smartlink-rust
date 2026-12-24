//! SmartLink GTK4 GUI.
//!
//! The GUI talks **only** to the daemon via `smartlink-ipc` and never starts its
//! own monitors. Closing the window exits this process only.

pub mod app;
pub mod bridge;
pub mod charts;
pub mod format;
pub mod pages;
pub mod tray;

pub use bridge::{DaemonSnapshot, GuiCommand, GuiUpdate};
pub use charts::{downsample_f64, ChartSeries};
pub use format::{
    bytes_human, category_label, device_label, format_mbps, format_ms, signal_bars, theme_label,
};

/// Application entry used by the `smartlink-gui` binary.
///
/// Returns a glib exit code; the daemon is not stopped when this process exits.
pub fn run() -> glib::ExitCode {
    use gtk4::prelude::*;

    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .init();

    let app = gtk4::Application::builder()
        .application_id("io.github.smartlink.SmartLink")
        .build();

    app.connect_activate(|app| {
        app::build_ui(app);
    });

    app.run()
}
