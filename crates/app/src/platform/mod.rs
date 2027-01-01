//! What goes straight to the system: the docked terminal, drag and clipboard, the menu bar.

#[cfg_attr(not(windows), path = "dock_macos.rs")]
pub mod dock;
#[cfg_attr(not(windows), path = "exchange_macos.rs")]
pub mod exchange;
#[cfg(target_os = "macos")]
pub mod menu_bar;
pub mod staging;
