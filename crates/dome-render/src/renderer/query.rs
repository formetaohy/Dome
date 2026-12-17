use super::*;
use crate::failure::message_failure;
use crate::pick::PickOutcome;

impl Renderer {
    pub fn take_captures(&mut self, world: &World) -> Result<Vec<Capture>, RenderFailure> {
        self.healthy()?;
        let result = self.settle_captures_inner(world);
        self.finish(result)?;
        Ok(self.captures.take())
    }

    pub fn capturing(&self) -> bool {
        self.captures.occupied()
    }

    pub fn pick(&mut self, view: usize, point: Vec2) -> Result<(), RenderFailure> {
        self.healthy()?;
        let result = self.pick_inner(view, point);
        self.finish(result)
    }

    fn pick_inner(&mut self, view: usize, point: Vec2) -> Result<(), RenderFailure> {
        if self.pick_frames.is_empty() {
            self.pick_result = Some(Pick::Stale);
            return Ok(());
        }
        if view >= self.pick_frames.len() {
            return Err(message_failure(
                &self.device,
                SubmitPoint::Pick,
                format!(
                    "a pick names the view {view} where the frame renders {} views",
                    self.pick_frames.len()
                ),
            ));
        }
        let frame = self.pick_frames[view];
        if !(point.x >= frame.rect.x as f32
            && point.y >= frame.rect.y as f32
            && point.x < (frame.rect.x + frame.rect.width) as f32
            && point.y < (frame.rect.y + frame.rect.height) as f32)
        {
            return Err(message_failure(
                &self.device,
                SubmitPoint::Pick,
                format!(
                    "a pick of {point:?} leaves the view {view} rect of {} by {} at ({}, {})",
                    frame.rect.width, frame.rect.height, frame.rect.x, frame.rect.y
                ),
            ));
        }
        if self.main_ids.is_empty() {
            self.pick_result = Some(Pick::Miss);
            return Ok(());
        }
        if self.picker.busy() {
            self.pick_queued = Some((view, point));
            self.pick_result = None;
            return Ok(());
        }
        self.launch_pick(view, point)
    }

    pub fn take_pick(&mut self) -> Result<Option<Pick>, RenderFailure> {
        self.healthy()?;
        let result = self.take_pick_inner();
        self.finish(result)
    }

    fn take_pick_inner(&mut self) -> Result<Option<Pick>, RenderFailure> {
        if let Some(result) = self.pick_result.take() {
            return Ok(Some(result));
        }
        let Some(outcome) = self.picker.take(&self.device)? else {
            return Ok(None);
        };
        let result = match outcome {
            PickOutcome::Miss => Pick::Miss,
            PickOutcome::Hit {
                view,
                entity,
                material,
                depth,
                face,
            } => match self.materials.handle(material) {
                Some(material) => Pick::Hit(PickHit {
                    view,
                    entity,
                    material,
                    depth,
                    face,
                }),
                None => Pick::Stale,
            },
        };
        if let Some((view, point)) = self.pick_queued.take() {
            self.launch_pick(view, point)?;
        }
        Ok(Some(result))
    }

    fn launch_pick(&mut self, view: usize, point: Vec2) -> Result<(), RenderFailure> {
        if self.pick_frames.is_empty() {
            self.pick_result = Some(Pick::Stale);
            return Ok(());
        }
        let frame = self.pick_frames[view];
        if self.main_ids.is_empty() {
            self.pick_result = Some(Pick::Miss);
            return Ok(());
        }
        self.pick_result = None;
        let point = Vec2::new(point.x - frame.rect.x as f32, point.y - frame.rect.y as f32);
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
            instances: self.instance_buffer.buffer(),
            bases: self.batch_bases.buffer(),
            meshes: &self.meshes,
            palette: self.palettes.binding(),
            materials: self.material_records.buffer().binding(0, materials),
            tables: &self.page_tables,
            pool,
            depth: &self.depth,
            depth_two_sided: &self.depth_two_sided,
            cull: &self.cull,
            hzb_sampler: &self.hzb_sampler,
        };
        self.picker
            .pick(&self.device, &self.queue, &frame, &resources, point)
    }
}
