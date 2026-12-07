//! Numbers beyond `f64` for incremental games, how they are written and the
//! usual curves prices and production follow.
//!
//! ```
//! use mge_num::{Big, Growth};
//!
//! let money = Big::from(1.5e300) * Big::from(1e300);
//! assert_eq!(money.short(), "1.5e600");
//!
//! let price = Growth::Exponential { base: Big::from(10.0), rate: 1.15 };
//! let (count, total) = price.affordable(0, Big::from(100.0));
//! assert_eq!(count, 6);
//! assert!(total <= Big::from(100.0));
//! ```

mod big;
mod format;
mod growth;
mod modifier;

pub use big::Big;
pub use format::{Format, Notation, ParseBigError, duration, suffix};
pub use growth::Growth;
pub use modifier::{ModOp, Modifier, Total};
