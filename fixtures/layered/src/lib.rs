pub mod app;
pub mod domain;
pub mod infra;
pub mod util;

/// A macro whose body names a crate path: the edge it makes is invisible.
#[macro_export]
macro_rules! connect_db {
    () => {
        $crate::infra::db::connect()
    };
}
