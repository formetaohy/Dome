#[derive(Default)]
pub(crate) struct Sparse {
    values: Vec<u32>,
}

impl Sparse {
    pub(crate) fn insert(&mut self, value: u32) -> bool {
        match self.values.binary_search(&value) {
            Ok(_) => false,
            Err(at) => {
                self.values.insert(at, value);
                true
            }
        }
    }

    pub(crate) fn remove(&mut self, value: u32) -> bool {
        match self.values.binary_search(&value) {
            Ok(at) => {
                self.values.remove(at);
                true
            }
            Err(_) => false,
        }
    }

    pub(crate) fn contains(&self, value: u32) -> bool {
        self.values.binary_search(&value).is_ok()
    }

    pub(crate) fn clear(&mut self) {
        self.values.clear();
    }

    pub(crate) fn at(&self, index: usize) -> u32 {
        self.values[index]
    }

    pub(crate) fn len(&self) -> usize {
        self.values.len()
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = u32> + '_ {
        self.values.iter().copied()
    }
}
