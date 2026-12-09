use super::*;

impl Renderer {
    pub fn take_captures(&mut self) -> Vec<Capture> {
        self.settle_captures();
        self.captures.take()
    }

    pub fn capturing(&self) -> bool {
        self.captures.occupied()
    }

    pub fn pick(&mut self, point: Vec2) {
        let Some(frame) = self.pick_frame.as_ref() else {
            self.pick_result = Some(Pick::Stale);
            return;
        };
        if self.main_ids.is_empty() {
            self.pick_result = Some(Pick::Miss);
            return;
        }
        self.pick_result = None;
        let materials = self.material_bytes();
        let pages = self.materials.page_count();
        let tables = (0..pages)
            .map(|page| {
                crate::batch::group(
                    &self.depth,
                    1,
                    &crate::batch::table_entries(
                        self.materials.textures(page),
                        self.materials.samplers(page),
                    ),
                )
            })
            .collect::<Vec<_>>();
        let resources = PickResources {
            visible: self.main_visible.buffer(),
            instances: self.instance_buffer.buffer(),
            arguments: self.main_arguments.buffer(),
            meshes: &self.meshes,
            palette: self.palettes.binding(),
            materials: self.material_records.buffer().binding(0, materials),
            tables: &tables,
            depth: &self.depth,
            depth_two_sided: &self.depth_two_sided,
        };
        self.picker
            .pick(&self.device, &self.queue, frame, &resources, point);
    }

    pub fn take_pick(&mut self) -> Option<Pick> {
        if let Some(result) = self.pick_result.take() {
            return Some(result);
        }
        self.picker.take()
    }
}
