use crate::binding::{BindGroup, Binding, ResourceKey};
use crate::identity::ResourceId;

const HELD: usize = 2;

struct Held {
    entries: Vec<ResourceKey>,
    group: BindGroup,
}

#[derive(Default)]
pub struct Resident {
    held: Vec<Held>,
    next: usize,
}

impl Resident {
    pub fn resolve(
        &mut self,
        layout: ResourceId,
        entries: &[Binding<'_>],
        build: impl FnOnce() -> BindGroup,
    ) -> BindGroup {
        for held in &self.held {
            if held.group.layout() == layout
                && held.entries.len() == entries.len()
                && held
                    .entries
                    .iter()
                    .zip(entries)
                    .all(|(held, entry)| *held == entry.key())
            {
                return held.group.clone();
            }
        }
        let group = build();
        assert!(
            group.layout() == layout,
            "a resident group answers the layout its caller names",
        );
        let held = Held {
            entries: entries.iter().map(Binding::key).collect(),
            group: group.clone(),
        };
        if self.held.len() < HELD {
            self.held.push(held);
        } else {
            let at = self.next % HELD;
            self.next += 1;
            self.held[at] = held;
        }
        group
    }

    pub fn group(&self) -> Option<&BindGroup> {
        self.held.last().map(|held| &held.group)
    }
}
