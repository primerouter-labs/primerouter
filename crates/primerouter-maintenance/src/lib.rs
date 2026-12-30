//! Offline product-local recovery; no configuration, database, login or network bootstrap.
mod domain;
mod infrastructure;
pub mod text;

pub use domain::{LocalResetErrorCode, Product};
pub use infrastructure::{
    Outcome, RuntimeLease, acquire_runtime, data_root, dispatch, planned_paths, schedule_reset,
};

pub fn recovery_hint(product: Product) -> String {
    let locale = std::env::var("LANG").unwrap_or_else(|_| "en".into());
    format!(
        "{}\n{}: maintenance reset-local-data --lang {}",
        text::labels(&locale).reset,
        product.name(),
        text::language(&locale)
    )
}
