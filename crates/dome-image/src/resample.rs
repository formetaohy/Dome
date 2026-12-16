pub(crate) fn first(index: usize, length: u32, next: u32) -> usize {
    (index as u64 * u64::from(length) / u64::from(next)) as usize
}
