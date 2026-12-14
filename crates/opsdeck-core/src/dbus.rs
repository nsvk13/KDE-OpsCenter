//! Session-bus names of the status service, API version 1.
//! See `docs/dbus-api.md` for the full contract.

/// Well-known name owned by the live daemon.
pub const BUS_NAME: &str = "io.github.opsdeck.OpsDeck1";

/// Well-known name owned by a demo daemon. Distinct from [`BUS_NAME`] so that a
/// demo instance can never answer for the live one.
pub const DEMO_BUS_NAME: &str = "io.github.opsdeck.OpsDeck1.Demo";

pub const OBJECT_PATH: &str = "/io/github/opsdeck/OpsDeck1";

pub const STATUS_INTERFACE: &str = "io.github.opsdeck.OpsDeck1.Status";

/// Prefix of the error names returned by the status interface.
pub const ERROR_PREFIX: &str = "io.github.opsdeck.OpsDeck1.Error";

/// Revision of the API within major version 1, published as the `Version`
/// property. Raised for backwards-compatible additions only.
pub const API_REVISION: u32 = 1;

pub const fn bus_name(demo: bool) -> &'static str {
    if demo { DEMO_BUS_NAME } else { BUS_NAME }
}
