//! Pure logic for PrintWrangler. Nothing here touches the network, Qt or GStreamer,
//! so all of it is unit-tested with plain `cargo test`.

pub mod camera;
pub mod config;
pub mod console;
pub mod filament;
pub mod grid;
pub mod notify;
pub mod status;
