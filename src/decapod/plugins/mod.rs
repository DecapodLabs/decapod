// Mandatory kernel modules (Ring-0 slim local kernel; offline one-shot `watcher`
// preserved in Ring-0 per DecapodLabs/propodus#1082#issuecomment-8171492483).
pub mod container;
pub mod doctor;
pub mod federation;
pub mod federation_ext;
pub mod health;
pub mod knowledge;
pub mod memoria_bridge;
pub mod policy;
pub mod verify;
pub mod watcher;
