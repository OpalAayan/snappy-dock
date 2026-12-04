//! XDG `.desktop` resolver, icon theme lookup, and pixmap cache for Snappy Dock.

pub mod cache;
pub mod desktop;
pub mod theme;

pub use cache::{CachedIcon, IconCache, IconFormat};
pub use desktop::{DesktopAppInfo, DesktopResolver, list_installed_apps};
pub use theme::{IconThemeResolver, list_installed_icon_themes};
pub use tiny_skia;
