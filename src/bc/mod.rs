//! Reolink's native "Baichuan" protocol (TCP 9000). Works even when the
//! camera's HTTP, RTSP and ONVIF services are switched off.

pub mod bcmedia;
pub mod conn;
pub mod crypto;
pub mod packet;
pub mod tree;
pub mod xml;

pub use conn::{BcConnection, BcError, Message, StreamKind};
