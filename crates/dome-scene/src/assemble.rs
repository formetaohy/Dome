use crate::component::ReferenceKind;
use crate::node::Node;
use crate::nodes::Nodes;
use crate::owner::Owned;
use crate::scene::Scene;
use crate::table::{Identified, Table};
use std::path::Path;
use std::sync::Arc;

pub(crate) trait Entry: Clone + PartialEq + Identified {
    fn table(scene: &mut Scene) -> &mut Table<Self>;

    fn held(scene: &Scene) -> &Table<Self>;
}

macro_rules! entries {
    ($($entry:ty => $field:ident;)+) => {
        $(
            impl Entry for $entry {
                fn table(scene: &mut Scene) -> &mut Table<Self> {
                    Arc::make_mut(&mut scene.$field)
                }

                fn held(scene: &Scene) -> &Table<Self> {
                    &scene.$field
                }
            }
        )+
    };
}

entries! {
    crate::image::ImageEntry => images;
    crate::sound::SoundEntry => sounds;
    crate::environment::EnvironmentEntry => environments;
    crate::mesh::MeshEntry => meshes;
    crate::material::MaterialEntry => materials;
    crate::model::ModelEntry => models;
    crate::skin::SkinEntry => skins;
    crate::animation::AnimationEntry => animations;
    crate::graph::GraphEntry => graphs;
}

impl Scene {
    pub(crate) fn place_node(&mut self, at: usize, node: Node) {
        if self.nodes[at] == node {
            return;
        }
        let held = Arc::new(node);
        self.nodes.replace(at, held);
    }

    pub(crate) fn replace_nodes(&mut self, nodes: Vec<Node>) {
        self.nodes = Nodes::from(nodes);
    }

    pub(crate) fn claim<E: Entry>(
        &mut self,
        kind: ReferenceKind,
        source: &Path,
        entry: E,
    ) -> Result<(), String> {
        let id = String::from(entry.id());
        Arc::make_mut(&mut self.owners).declare(source, kind, &id);
        if let Some(at) = E::held(self).index_of(&id) {
            if E::held(self)[at] == entry {
                return Ok(());
            }
            return Err(format!(
                "the scene holds the {} {id} of another source",
                kind.name(),
            ));
        }
        E::table(self).push(entry);
        Arc::make_mut(&mut self.owners).insert(Owned {
            kind,
            id,
            source: source.to_path_buf(),
        });
        Ok(())
    }

    pub(crate) fn add_prefab(&mut self, path: &Path) {
        Arc::make_mut(&mut self.prefabs).insert(path.to_path_buf());
    }

    pub(crate) fn declare(&mut self, source: &Path, kind: ReferenceKind, id: &str) {
        Arc::make_mut(&mut self.owners).declare(source, kind, id);
    }
}
