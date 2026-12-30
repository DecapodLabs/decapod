//! Subsystem registration — centralizes all DB initialization functions.
//!
//! Adding a new subsystem: append one entry to `SUBSYSTEMS`.

use crate::core::todo;
use crate::core::{db, error};
use crate::plugins::{federation, health, policy};
use std::path::Path;

pub(crate) struct SubsystemInit {
    /// Subsystem identifier (used for diagnostics and future registry queries).
    #[allow(dead_code)]
    pub name: &'static str,
    pub initialize_db: fn(&Path) -> Result<(), error::DecapodError>,
}

/// All subsystems that require database initialization.
/// Order matters for daemonless first-start reliability — sequential execution
/// avoids SQLite contention during bootstrap.
pub(crate) const SUBSYSTEMS: &[SubsystemInit] = &[
    SubsystemInit {
        name: "todo",
        initialize_db: todo::initialize_todo_db,
    },
    SubsystemInit {
        name: "health",
        initialize_db: health::initialize_health_db,
    },
    SubsystemInit {
        name: "policy",
        initialize_db: policy::initialize_policy_db,
    },
    SubsystemInit {
        name: "knowledge",
        initialize_db: db::initialize_knowledge_db,
    },
    SubsystemInit {
        name: "federation",
        initialize_db: federation::initialize_federation_db,
    },
];

/// Initialize all subsystem databases sequentially.
pub(crate) fn initialize_all_dbs(data_root: &Path) -> Result<(), error::DecapodError> {
    if crate::core::state_runtime::is_state_store_root(data_root) {
        return Ok(());
    }
    for sub in SUBSYSTEMS {
        (sub.initialize_db)(data_root)?;
    }
    Ok(())
}
