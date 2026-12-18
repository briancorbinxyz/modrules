use super::pricing::price;

pub struct Order(pub u32);

pub fn total(order: &Order) -> u32 {
    price(order.0)
}

/// Violation 1: domain names infra directly.
pub fn persist(order: &Order) {
    crate::infra::db::write(order.0);
}

/// Violation 2, hidden: through a local macro_rules body.
pub fn reconnect() {
    crate::connect_db!();
}

/// Violation 3, cfg'd out under default features: not seen.
#[cfg(feature = "fast")]
pub fn fast_path() {
    crate::infra::cache::warm();
}
