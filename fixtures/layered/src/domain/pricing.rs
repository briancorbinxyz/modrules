// Cycle: pricing -> order -> pricing.
use super::order::Order;

pub fn price(units: u32) -> u32 {
    units * 2
}

pub fn price_order(order: &Order) -> u32 {
    price(order.0)
}
