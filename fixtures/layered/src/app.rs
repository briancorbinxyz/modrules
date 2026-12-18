use crate::domain::{order::Order, Repository};
use crate::infra::db::Db;

pub fn run() {
    let db = Db;
    db.save(1);
    generic_save(&db);
    let _ = crate::domain::order::total(&Order(1));
}

fn generic_save<R: Repository>(repo: &R) {
    repo.save(2);
}
