//! The semantic layer: metrics by dimensions over time, which callers ask for
//! by name and never write as SQL.

pub mod compile;
pub mod definition;
pub mod sources;

pub use compile::{Bind, Compiled, QueryError, Rollups, compile, compile_with};
pub use definition::{Catalog, DefinitionError, MetricDefinition};
