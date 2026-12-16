use std::ops::Range;

pub(crate) fn of(sorted: &[u32], runs: &mut Vec<Range<u32>>) {
    let mut start = 0;
    while start < sorted.len() {
        let mut end = start + 1;
        while end < sorted.len() && sorted[end] == sorted[end - 1] + 1 {
            end += 1;
        }
        runs.push(sorted[start]..sorted[end - 1] + 1);
        start = end;
    }
}
