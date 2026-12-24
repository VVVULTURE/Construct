//! Units, typed quantities, the expression language and the parameter table.
//!
//! Every numeric input in Construct is an expression string evaluated here, so any feature
//! value can reference user parameters and recompute when they change.

pub mod expr;
pub mod table;
pub mod units;

pub use expr::{Expr, ExprError, rename};
pub use table::{Evaluated, Param, ParamTable, is_valid_name};
pub use units::{Dim, LengthUnit, Quantity, trim};
