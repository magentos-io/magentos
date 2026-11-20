//! User resource handlers: read only. Users are accounts of the identity
//! service, which creates and changes them; the control plane keeps a copy
//! fed by its events.

pub(crate) mod get;
pub(crate) mod list;
