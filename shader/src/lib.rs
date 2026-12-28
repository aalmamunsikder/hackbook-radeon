//! Turns Apple's compiled Metal shaders into code for AMD's RDNA 3 cards (RX 7000), and checks that code without a card.
pub mod air;
pub mod card;
pub mod compare;
pub mod entry;
pub mod functions;
pub mod half;
pub mod llvm;
pub mod pc;
pub mod texture;
pub mod translate;
