//! Virtual address spaces and user-memory access.
//!
//! Address-space policy is architecture-neutral; the hardware page-table
//! backend is supplied by `ostd::hal::paging`.

mod table;
pub use table::{AddressSpace, PageTable, RootPageNumber};
