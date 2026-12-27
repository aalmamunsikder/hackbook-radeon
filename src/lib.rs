//! What Apple's Radeon drivers already have for a chip, and what our driver has to add.
//!
//! Sources: AMD's open Linux driver (MIT), AMD's published firmware, and Apple's binaries as macOS installs them.
//! No code and no findings of NootRX or NootedRed are used here: their licence forbids it.
pub mod chips;
pub mod collection;
pub mod firmware;
pub mod image;
pub mod pack;
pub mod survey;
