// Mandatory kernel modules (Ring-0 slim local kernel; 18 optional plugins permanently extracted in #2803).
pub mod container;
pub mod doctor;
pub mod federation;
pub mod federation_ext;
pub mod health;
pub mod knowledge;
pub mod memoria_bridge;
pub mod policy;
pub mod verify;
