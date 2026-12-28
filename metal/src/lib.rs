//! Drawing on the RX 7600. What Metal asks for becomes orders for the card: `orders` writes them, `names` has the registers, `draw` the
//! state of a draw, `pictures` the pictures, `space` the memory, `side` holds it together,
//! `object` and `apple` read what macOS hands over, `own` has our own shaders.
//! `paint` is the drawing part of the made-up card, `reach` its way to the memory, `registers` those that it looks at.
pub mod apple;
pub mod draw;
pub mod names;
pub mod object;
pub mod orders;
pub mod own;
pub mod paint;
pub mod pictures;
pub mod reach;
pub mod registers;
pub mod side;
pub mod space;
