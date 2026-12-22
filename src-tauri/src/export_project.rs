//! Thin re-export shim: the IR-driven project export moved to `lumen-export`
//! (M2-4). All existing shell paths (`crate::export_project::…`) keep working.

pub use lumen_export::export_project::*;
