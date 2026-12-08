//! The client side of DevCat remote access: one QUIC connection per paired computer, calls answered
//! by id, events from the computer handed to the app through a `Sink`. No Tauri code: DevCat Mobile
//! (`mobile/src-tauri`) and the desktop app's Computers (`src-tauri/src/computers.rs`) both use it.
pub mod client;
pub mod store;
