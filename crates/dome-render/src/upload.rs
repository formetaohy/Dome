use dome_gpu::{GpuBuffer, Queue, ResourceId};

pub(crate) struct Upload<T> {
    held: Option<(ResourceId, Vec<T>)>,
}

impl<T> Default for Upload<T> {
    fn default() -> Self {
        Self { held: None }
    }
}

impl<T: bytemuck::Pod + Clone + PartialEq> Upload<T> {
    pub(crate) fn write(&mut self, queue: &Queue, buffer: &GpuBuffer, records: &[T]) {
        let identity = buffer.identity();
        let stale = self.held.as_ref().is_none_or(|(held, records_held)| {
            *held != identity || records_held.len() != records.len()
        });
        if stale {
            buffer.write(queue, bytemuck::cast_slice(records));
            self.held = Some((identity, records.to_vec()));
            return;
        }
        let (_, held) = self
            .held
            .as_mut()
            .expect("a fresh upload holds its records");
        let mut at = 0;
        while at < records.len() {
            if held[at] == records[at] {
                at += 1;
                continue;
            }
            let start = at;
            while at < records.len() && held[at] != records[at] {
                held[at].clone_from(&records[at]);
                at += 1;
            }
            buffer.write_at(
                queue,
                start as u64 * std::mem::size_of::<T>() as u64,
                bytemuck::cast_slice(&records[start..at]),
            );
        }
    }
}
