//! Computes driving routes from one static file that is only ever read in small pieces.
//!
//! This crate does no input or output. [`Road::route`] either answers, or says which byte
//! ranges it still needs. The caller fetches them in any way it likes, hands them over with
//! [`Road::supply`], and asks again. The same code therefore runs in a browser, on a phone
//! and in tests.

mod blocks;
mod directions;
pub mod fmt;
mod route;

pub use blocks::{BadFile, Range};
pub use directions::{Leg, Turn};
pub use route::{Detail, Outcome, Road, Route, Snap, FIRST_READ, MOST_READS};
