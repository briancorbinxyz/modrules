pub mod order;
pub mod pricing;

pub trait Repository {
    fn save(&self, id: u32);
}
