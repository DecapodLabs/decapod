//! Methodology-facing runtime mappings.

pub use crate::core::proof;
pub use crate::core::repomap;
#[cfg(feature = "legacy-bundled-plugins")]
pub use crate::plugins::context;
pub use crate::plugins::knowledge;
