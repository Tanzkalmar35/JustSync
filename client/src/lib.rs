pub mod adapters;
pub mod context;
pub mod internal;
pub mod logger;

pub type Error = Box<dyn std::error::Error + Send + Sync>;
