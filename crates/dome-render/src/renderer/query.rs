use super::*;
use crate::failure::message_failure;
use crate::pick::{PickOutcome, PickSnapshot};

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(super) struct PickCacheKey {
    pub(super) snapshot: PickSnapshot,
    point: [u32; 2],
}

pub(super) struct PickRequest {
    pub(super) tag: u64,
    pub(super) view: usize,
    pub(super) point: Vec2,
}

pub(super) enum PickActive {
    Ready {
        tag: u64,
        pick: Pick,
    },
    Pending {
        tag: u64,
        view: usize,
        point: Vec2,
        epoch: u64,
        key: PickCacheKey,
    },
}

pub(super) fn pick_version(world: &World) -> [u64; 8] {
    [
        world.generation::<MeshInstance>(),
        world.generation::<WorldTransform>(),
        world.generation::<Skin>(),
        world.generation::<MorphWeights>(),
        world.generation::<EffectiveHidden>(),
        world.generation::<dome_material::MaterialOverride>(),
        world.generation::<MaterialBinding>(),
        world.generation::<dome_ecs::Parent>(),
    ]
}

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

    pub(super) fn invalidate_picks(&mut self) {
        self.pick_frames.clear();
        self.pick_epoch = self.pick_epoch.wrapping_add(1);
        self.pick_cache.clear();
    }

    pub fn pick(&mut self, view: usize, point: Vec2) -> Result<(), RenderFailure> {
        self.pick_tagged(0, view, point)
    }

    pub fn pick_tagged(&mut self, tag: u64, view: usize, point: Vec2) -> Result<(), RenderFailure> {
        self.healthy()?;
        let result = self.request_pick(tag, view, point);
        self.finish(result)
    }

    fn request_pick(&mut self, tag: u64, view: usize, point: Vec2) -> Result<(), RenderFailure> {
        if self.device.lost() {
            return Err(message_failure(
                &self.device,
                SubmitPoint::Pick,
                "the device is lost before a pick starts",
            ));
        }
        if !self.pick_frames.is_empty() {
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
        }
        self.pick_requests
            .push_back(PickRequest { tag, view, point });
        if self.pick_active.is_none() {
            self.pump_pick()?;
        }
        Ok(())
    }

    pub fn take_pick(&mut self) -> Result<Option<Pick>, RenderFailure> {
        Ok(self.take_tagged_pick()?.map(|(_, pick)| pick))
    }

    pub fn take_tagged_pick(&mut self) -> Result<Option<(u64, Pick)>, RenderFailure> {
        self.healthy()?;
        let result = self.take_tagged_pick_inner();
        self.finish(result)
    }

    fn take_tagged_pick_inner(&mut self) -> Result<Option<(u64, Pick)>, RenderFailure> {
        match self.pick_active.take() {
            Some(PickActive::Ready { tag, pick }) => {
                self.pump_pick()?;
                Ok(Some((tag, pick)))
            }
            Some(PickActive::Pending {
                tag,
                view,
                point,
                epoch,
                key,
            }) => {
                let Some(outcome) = self.picker.take(&self.device)? else {
                    self.pick_active = Some(PickActive::Pending {
                        tag,
                        view,
                        point,
                        epoch,
                        key,
                    });
                    return Ok(None);
                };
                let pick = self.outcome_pick(outcome);
                if epoch == self.pick_epoch {
                    self.pick_cache.insert(key, pick);
                }
                self.pump_pick()?;
                Ok(Some((tag, pick)))
            }
            None => {
                self.pump_pick()?;
                if let Some(PickActive::Ready { tag, pick }) = self.pick_active.take() {
                    self.pump_pick()?;
                    Ok(Some((tag, pick)))
                } else {
                    Ok(None)
                }
            }
        }
    }

    fn outcome_pick(&self, outcome: PickOutcome) -> Pick {
        match outcome {
            PickOutcome::Miss => Pick::Miss,
            PickOutcome::Hit {
                view,
                entity,
                material,
                depth,
                face,
                position,
                normal,
                uv,
            } => match self.materials.handle(material) {
                Some(material) => Pick::Hit(PickHit {
                    view,
                    entity,
                    material,
                    depth,
                    face,
                    position,
                    normal,
                    uv,
                }),
                None => Pick::Stale,
            },
        }
    }

    fn pump_pick(&mut self) -> Result<(), RenderFailure> {
        if self.pick_active.is_some() {
            return Ok(());
        }
        let Some(request) = self.pick_requests.pop_front() else {
            return Ok(());
        };
        if self.pick_frames.is_empty() {
            self.pick_active = Some(PickActive::Ready {
                tag: request.tag,
                pick: Pick::Stale,
            });
            return Ok(());
        }
        let key = self.pick_key(request.view, request.point);
        if let Some(cached) = self.pick_cache.get(&key).copied() {
            self.pick_active = Some(PickActive::Ready {
                tag: request.tag,
                pick: cached,
            });
            return Ok(());
        }
        if self.main_ids.is_empty() {
            self.pick_active = Some(PickActive::Ready {
                tag: request.tag,
                pick: Pick::Miss,
            });
            return Ok(());
        }
        let epoch = self.pick_epoch;
        self.launch_pick(request.view, request.point)?;
        self.pick_active = Some(PickActive::Pending {
            tag: request.tag,
            view: request.view,
            point: request.point,
            epoch,
            key,
        });
        Ok(())
    }

    fn pick_key(&self, view: usize, point: Vec2) -> PickCacheKey {
        PickCacheKey {
            snapshot: self.pick_frames[view].snapshot(),
            point: [point.x.to_bits(), point.y.to_bits()],
        }
    }

    fn launch_pick(&mut self, view: usize, point: Vec2) -> Result<(), RenderFailure> {
        assert!(
            !self.picker.busy(),
            "a renderer launches one pick before the previous one answers"
        );
        let frame = self.pick_frames[view];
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
