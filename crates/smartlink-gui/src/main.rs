//! SmartLink GTK4 desktop client.
//!
//! Talks only to `smartlink-daemon` over Unix IPC. Closing this window exits the
//! GUI process; the daemon keeps running.

fn main() -> glib::ExitCode {
    smartlink_gui::run()
}
