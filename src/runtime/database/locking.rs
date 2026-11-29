use super::{Area, WorkAreas};

#[derive(Default)]
pub(super) struct Locks {
    file: bool,
    records: Vec<i64>,
}

impl Locks {
    pub(super) fn lock_file(&mut self) {
        self.records.clear();
        self.file = true;
    }

    fn add_record(&mut self, record: i64) -> bool {
        if !(1..=i64::from(u32::MAX)).contains(&record) {
            return false;
        }
        if !self.file && !self.records.contains(&record) {
            self.records.push(record);
        }
        true
    }

    pub(super) fn unlock_record(&mut self, record: Option<i64>) {
        if let Some(record) = record {
            self.records.retain(|&locked| locked != record);
        } else {
            self.records.clear();
        }
    }

    pub(super) fn records(&self) -> &[i64] {
        &self.records
    }
}

impl Area {
    pub(super) fn lock_record(&mut self, record: Option<i64>) -> bool {
        if let Some(record) = record {
            return self.locks.add_record(record);
        }
        self.locks = Locks::default();
        self.record
            .is_none_or(|current| self.locks.add_record(current as i64 + 1))
    }
}

impl WorkAreas {
    pub(super) fn unlock(&mut self, all: bool) {
        let areas = if all {
            &mut self.areas[..]
        } else {
            &mut self.areas[self.current..=self.current]
        };
        for area in areas.iter_mut().flatten() {
            area.locks = Locks::default();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Locks;

    #[test]
    fn file_lock_covers_records_and_replaces_the_lock_list() {
        let mut locks = Locks::default();
        assert!(locks.add_record(3));
        assert!(locks.add_record(1));
        assert!(locks.add_record(3));
        assert_eq!(locks.records(), &[3, 1]);

        locks.lock_file();
        assert!(locks.file);
        assert!(locks.add_record(2));
        locks.unlock_record(None);
        assert!(locks.file);
        assert!(locks.records().is_empty());
    }
}
