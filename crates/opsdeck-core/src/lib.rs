//! Shared public contract of OpsDeck: identifiers, D-Bus names and the status
//! snapshot consumed by the CLI and the Plasma widget.

pub mod dbus;
mod id;
pub mod snapshot;

pub use id::{PROVIDER_ID_MAX_LEN, ProviderId, ProviderIdError, validate as validate_provider_id};
