//! Third-party notch plugins: manifests, the request/response protocol, and
//! the store of what is installed.
//!
//! A plugin is a directory with a `plugin.json` and an entry script. Venu
//! reads the manifest, validates it, and (in the platform layer) runs the
//! script with a [`protocol::PluginRequest`] on stdin; the script answers with
//! a [`protocol::PluginResponse`] describing a pill, a pod, a panel built from
//! [`protocol::WidgetNode`]s, and optionally a toast. Nothing here draws or
//! spawns: this crate only owns the rules and the state.

pub mod manifest;
pub mod protocol;
pub mod store;

pub use manifest::*;
pub use protocol::*;
pub use store::*;
