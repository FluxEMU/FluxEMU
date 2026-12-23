mod audio;
#[cfg(feature = "egui")]
mod framebuffer;
#[cfg(feature = "egui")]
mod graphics;
#[cfg(feature = "egui")]
mod touchscreen;
#[cfg(feature = "egui")]
mod wakeup;

pub use audio::AudioRuntime;
#[cfg(feature = "egui")]
pub use graphics::{GraphicsRuntime, open_graphics_runtime};
#[cfg(feature = "egui")]
pub use touchscreen::Touchscreen;
#[cfg(feature = "egui")]
pub use wakeup::Wakeup;
