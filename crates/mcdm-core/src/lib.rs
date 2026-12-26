pub mod bridge;
pub mod capture;
pub mod clipboard;
pub mod cookies;
pub mod models;
pub mod segmented;
pub mod settings;
pub mod store;
pub mod video;
pub mod windows_integration;

pub const APP_NAME: &str = "MC Download Manager";
pub const BRIDGE_APP_NAME: &str = "MCDownloadManager";
pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");
pub const BUNDLED_EXTENSION_VERSION: &str = "1.4.1";
pub const DEFAULT_SERVER_PORT: u16 = 48213;
