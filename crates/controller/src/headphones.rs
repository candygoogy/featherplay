//! Offline headphone EQ catalogue (OPRA `FPHQ` v1) and fast search.
//!
//! The packed catalogue (`data/headphones/headphones_v1.fphq.deflate`) is inflated lazily on
//! first use, off the UI thread, shared while open through a weak reference, and dropped
//! immediately once no picker or lookup holds an `Arc<HeadphoneCatalogue>`. Someone who never
//! opens headphone tuning pays zero heap memory and zero startup time.

mod catalogue;
mod search;

pub use catalogue::{
    CatalogueError, CurveInfo, HeadphoneCatalogue, HeadphoneSubtype, ModelHit, ModelId,
    ResolvedCurve,
};
pub use search::MAX_RESULTS;
