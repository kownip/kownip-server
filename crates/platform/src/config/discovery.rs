//! The settings of what lets apps find this server on the local network.

/// Whether searching apps get an answer.
pub const ENABLED_KEY: &str = "KOWNIP_LOCAL_DISCOVERY";
/// The UDP port of their question; 0 for the number of the HTTP port.
pub const PORT_KEY: &str = "KOWNIP_LOCAL_DISCOVERY_PORT";
