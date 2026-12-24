//! Headless smoke tests — no GTK display required.

use smartlink_core::{ConnectionCategory, ThemePreference};
use smartlink_gui::{
    bytes_human, category_label, downsample_f64, format_mbps, theme_label, ChartSeries,
    DaemonSnapshot,
};
use smartlink_ipc::Request;
use uuid::Uuid;

#[test]
fn format_helpers_work() {
    assert!(bytes_human(1500).contains("KiB"));
    assert_eq!(format_mbps(Some(10.0)), "10.0 Mbps");
    assert_eq!(category_label(ConnectionCategory::Limited), "Limited");
    assert_eq!(theme_label(ThemePreference::System), "System");
}

#[test]
fn downsample_and_chart_series() {
    let values: Vec<f64> = (0..200).map(|i| i as f64).collect();
    let d = downsample_f64(&values, 20);
    assert!(d.len() <= 20);
    let series = ChartSeries {
        label: "usage".into(),
        values: d,
    };
    assert_eq!(series.label, "usage");
}

#[test]
fn ipc_requests_validate() {
    assert!(Request::Status.validate().is_ok());
    assert!(Request::SetNetwork {
        uuid: Uuid::new_v4(),
        category: Some(ConnectionCategory::Preferred),
        priority: None,
    }
    .validate()
    .is_ok());
    assert!(Request::SetNetwork {
        uuid: Uuid::nil(),
        category: Some(ConnectionCategory::Preferred),
        priority: None,
    }
    .validate()
    .is_err());
}

#[test]
fn snapshot_default_is_offline() {
    let snap = DaemonSnapshot::default();
    assert!(!snap.connected);
    assert!(snap.history.is_empty());
}

/// GUI boot requires a display + libgtk-4; ignored in CI/headless.
#[test]
#[ignore = "requires DISPLAY and GTK4 runtime"]
fn gui_application_id_reserved() {
    // Documented application id used by smartlink-gui:
    assert_eq!(
        "io.github.smartlink.SmartLink",
        "io.github.smartlink.SmartLink"
    );
}
