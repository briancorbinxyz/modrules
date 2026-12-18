use crate::domain::Repository;
use crate::util::*;

pub struct Db;

pub fn connect() -> Db {
    Db
}

pub fn write(id: u32) {
    log_line(id);
}

impl Repository for Db {
    fn save(&self, id: u32) {
        write(id)
    }
}
