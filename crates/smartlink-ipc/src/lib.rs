//! Unix domain socket IPC for SmartLink daemon ↔ CLI.
//!
//! Wire format: `u32` little-endian length prefix followed by a UTF-8 JSON body.

pub mod client;
pub mod error;
pub mod framing;
pub mod lock;
pub mod paths;
pub mod protocol;
pub mod server;

pub use client::{call_default, IpcClient};
pub use error::{IpcError, Result};
pub use lock::InstanceLock;
pub use paths::IpcPaths;
pub use protocol::{DoctorReport, Request, Response};
pub use server::{serve_one, IpcServer};
