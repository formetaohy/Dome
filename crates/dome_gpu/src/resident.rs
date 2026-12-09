use crate::binding::{BindGroup, Binding, ResourceKey};
use crate::identity::ResourceId;

struct Held {
    entries: Vec<ResourceKey>,
    group: BindGroup,
}

#[derive(Default)]
pub struct Resident {
    held: Option<Held>,
}

impl Resident {
    pub fn resolve(
        &mut self,
        layout: ResourceId,
        entries: &[Binding<'_>],
        build: impl FnOnce() -> BindGroup,
    ) -> BindGroup {
        if let Some(held) = self.held.as_ref()
            && held.group.layout() == layout
            && held.entries.len() == entries.len()
            && held
                .entries
                .iter()
                .zip(entries)
                .all(|(held, entry)| *held == entry.key())
        {
            return held.group.clone();
        }
        let group = build();
        assert!(
            group.layout() == layout,
            "a resident group answers the layout its caller names",
        );
        self.held = Some(Held {
            entries: entries.iter().map(Binding::key).collect(),
            group: group.clone(),
        });
        group
    }

    pub fn group(&self) -> Option<&BindGroup> {
        self.held.as_ref().map(|held| &held.group)
    }
}
