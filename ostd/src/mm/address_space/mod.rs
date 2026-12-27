//! Virtual address spaces and user-memory access.
//!
//! Address-space policy is architecture-neutral; the hardware page-table
//! backend is supplied by `ostd::hal::paging`.

mod paging;
mod table;
pub(crate) use paging::PagingArch;
pub use table::{AddressSpace, PageTable, RootPageNumber};
