//! A made-up Radeon RX 7600. It answers like the card as far as our driver has come, and writes down what a driver does with it.
//! Everything it says about itself comes from AMD's Linux driver (MIT); the register bases are those of the RX 6600 family,
//! because no table of a real RX 7600 is here yet.
pub mod card;
pub mod drive;
pub mod forward;
pub mod life;
pub mod picture;
pub mod rom;
pub mod run;
pub mod screens;
pub mod table;
pub mod wire;
pub mod work;
