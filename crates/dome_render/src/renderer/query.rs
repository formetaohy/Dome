use super::*;

impl Renderer {
    pub fn take_captures(&mut self, world: &World) -> Vec<Capture> {
        self.settle_captures(world);
        self.captures.take()
    }

    pub fn capturing(&self) -> bool {
        self.captures.occupied()
    }

    pub fn pick(&mut self, point: Vec2) {
        if self.pick_frame.is_none() {
            self.pick_result = Some(Pick::Stale);
            return;
        }
        if self.main_ids.is_empty() {
            self.pick_result = Some(Pick::Miss);
            return;
        }
        if self.picker.busy() {
            self.pick_queued = Some(point);
            self.pick_result = None;
            return;
        }
        self.launch_pick(point);
    }

    pub fn take_pick(&mut self) -> Option<Pick> {
        if let Some(result) = self.pick_result.take() {
            return Some(result);
        }
        let result = self.picker.take()?;
        if let Some(point) = self.pick_queued.take() {
            self.launch_pick(point);
        }
        Some(result)
    }

    fn launch_pick(&mut self, point: Vec2) {
        let Some(frame) = self.pick_frame else {
            self.pick_result = Some(Pick::Stale);
            return;
        };
        if self.main_ids.is_empty() {
            self.pick_result = Some(Pick::Miss);
            return;
        }
        self.pick_result = None;
        let materials = self.material_bytes();
        let used = self.picker.pages(&self.meshes).collect::<Vec<_>>();
        self.page_tables.clear();
        self.page_tables
            .resize(self.materials.page_count() as usize, None);
        for page in used {
            let at = page as usize;
            if self.page_tables[at].is_none() {
                let group = self.page_group(page);
                self.page_tables[at] = Some(group);
            }
        }
        let pool = self.pool_group();
        let resources = PickResources {
            visible: self.main_visible.buffer(),
            instances: self.instance_buffer.buffer(),
            arguments: self.main_arguments.buffer(),
            meshes: &self.meshes,
            palette: self.palettes.binding(),
            materials: self.material_records.buffer().binding(0, materials),
            tables: &self.page_tables,
            pool,
            depth: &self.depth,
            depth_two_sided: &self.depth_two_sided,
        };
        self.picker
            .pick(&self.device, &self.queue, &frame, &resources, point);
    }
}
