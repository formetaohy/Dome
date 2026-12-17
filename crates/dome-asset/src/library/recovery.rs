use super::stage::{Salvaged, SalvagedEnvironment, SalvagedMesh, SalvagedTexture};
use super::work::{Asset, Entry, EnvironmentData, EnvironmentSource, PreparedTexture, TextureKey};
use super::{Digest, EnvironmentRecord, Library, MeshRecord, texture_footprint};
use dome_math::Vec3;
use dome_render::environment::{Atmosphere, BakeRequest, Baked};
use dome_render::{Environment, Mesh, Renderer, Sampler, Texture, TextureUsages};
use std::collections::{BTreeSet, VecDeque};
use std::sync::{Arc, OnceLock};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum RecoveryState {
    #[default]
    Idle,
    Recovering,
    Recovered,
    Failed(String),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RecoveryStats {
    pub attempts: u64,
    pub completed: u64,
    pub failed: u64,
    pub resumed: u64,
    pub skipped: u64,
    pub textures: u64,
    pub meshes: u64,
    pub environments: u64,
    pub bakes_resumed: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecoveryProgress {
    Pending,
    Completed,
}

struct ActiveEnvironment {
    request: BakeRequest,
    panorama: Texture,
    sampler: Sampler,
    atmosphere: Option<Atmosphere>,
}

enum RecoveryJob {
    Texture {
        key: TextureKey,
        source: Box<PreparedTexture>,
        texture: Option<Texture>,
        level: u32,
        row: u32,
        write_ledger: bool,
    },
    Mesh {
        id: String,
        fingerprint: Option<Digest>,
        cooked: Arc<dome_render::CookedMesh>,
        mesh: Option<Mesh>,
    },
    Environment(Box<EnvironmentJob>),
}

struct EnvironmentJob {
    id: String,
    fingerprint: Option<Digest>,
    capture: bool,
    source: Arc<EnvironmentData>,
    active: Option<ActiveEnvironment>,
    completed_texels: u32,
    finished: Option<Baked>,
}

enum Step {
    Done,
    Again,
    Pending,
    Waiting,
}

#[derive(Default)]
pub(super) struct Recovery {
    state: RecoveryState,
    stats: RecoveryStats,
    device: Option<u64>,
    jobs: VecDeque<RecoveryJob>,
    finished: u64,
    finalizing: bool,
}

impl Recovery {
    pub(super) fn state(&self) -> RecoveryState {
        self.state.clone()
    }

    pub(super) fn stats(&self) -> RecoveryStats {
        self.stats
    }

    pub(super) fn pending(&self) -> usize {
        self.jobs.len() + usize::from(self.finalizing)
    }

    fn has_work(&self) -> bool {
        !self.jobs.is_empty() || self.finalizing
    }

    fn invalidate_gpu(&mut self) {
        for job in &mut self.jobs {
            match job {
                RecoveryJob::Texture {
                    texture,
                    level,
                    row,
                    ..
                } => {
                    *texture = None;
                    *level = 0;
                    *row = 0;
                }
                RecoveryJob::Mesh { mesh, .. } => *mesh = None,
                RecoveryJob::Environment(job) => {
                    job.active = None;
                    job.completed_texels = 0;
                    job.finished = None;
                }
            }
        }
        self.device = None;
        self.finished = 0;
        self.finalizing = false;
    }

    fn preserved_units(&self) -> u64 {
        let mut units = self.finished;
        for job in &self.jobs {
            match job {
                RecoveryJob::Texture {
                    texture: Some(texture),
                    level,
                    row,
                    ..
                } => {
                    for at in 0..*level {
                        units = units.saturating_add(u64::from(texture.level_row_count(at)));
                    }
                    units = units.saturating_add(u64::from(*row));
                }
                RecoveryJob::Environment(job) => {
                    units = units.saturating_add(u64::from(job.completed_texels));
                }
                _ => {}
            }
        }
        if self.finalizing {
            units = units.saturating_add(1);
        }
        units
    }
}

impl Library {
    pub fn recovery_state(&self) -> RecoveryState {
        self.recovery.state()
    }

    pub fn recovery_stats(&self) -> RecoveryStats {
        self.recovery.stats()
    }

    pub fn recovery_pending(&self) -> usize {
        self.recovery.pending()
    }

    pub fn recovering(&self) -> bool {
        matches!(self.recovery.state, RecoveryState::Recovering)
    }

    pub fn recover(&mut self, renderer: &mut Renderer) -> Result<(), String> {
        self.recovery.stats.attempts = self.recovery.stats.attempts.saturating_add(1);
        let previous = self.recovery.state.clone();
        if matches!(previous, RecoveryState::Recovered)
            && self.recovery.device == Some(renderer.device_identity())
            && !renderer.device_lost()
        {
            return Ok(());
        }
        if matches!(previous, RecoveryState::Recovering)
            && self.recovery.device == Some(renderer.device_identity())
            && !renderer.device_lost()
        {
            return Ok(());
        }
        if renderer.device_lost() {
            self.recovery.device = None;
            self.recovery.invalidate_gpu();
            return self.recovery_failed(String::from(
                "the graphics device is lost before the asset recovery starts",
            ));
        }
        let resumed = matches!(previous, RecoveryState::Failed(_));
        if resumed {
            self.recovery.stats.resumed = self.recovery.stats.resumed.saturating_add(1);
        }
        let same_device = resumed && self.recovery.device == Some(renderer.device_identity());
        if same_device && self.recovery.has_work() {
            let skipped = self.recovery.preserved_units();
            self.recovery.stats.skipped = self.recovery.stats.skipped.saturating_add(skipped);
            self.recovery.finished = 0;
            self.recovery.state = RecoveryState::Recovering;
            return Ok(());
        }
        self.rebuild_jobs(renderer)?;
        self.recovery.state = RecoveryState::Recovering;
        Ok(())
    }

    pub fn poll_recovery(
        &mut self,
        renderer: &mut Renderer,
        budget: u64,
    ) -> Result<RecoveryProgress, String> {
        match self.recovery.state {
            RecoveryState::Recovered => return Ok(RecoveryProgress::Completed),
            RecoveryState::Recovering => {}
            RecoveryState::Idle | RecoveryState::Failed(_) => {
                return Err(String::from(
                    "the asset recovery polls without an active recovery",
                ));
            }
        }
        if renderer.device_lost() {
            self.recovery.device = None;
            self.recovery.invalidate_gpu();
            return self
                .recovery_failed(String::from(
                    "the graphics device is lost during asset recovery",
                ))
                .map(|_| RecoveryProgress::Pending);
        }
        match self.advance_recovery(renderer, budget) {
            Ok(true) => {
                self.recovery.stats.completed = self.recovery.stats.completed.saturating_add(1);
                self.recovery.state = RecoveryState::Recovered;
                Ok(RecoveryProgress::Completed)
            }
            Ok(false) => Ok(RecoveryProgress::Pending),
            Err(message) => {
                if renderer.device_lost() {
                    self.recovery.device = None;
                    self.recovery.invalidate_gpu();
                }
                self.recovery_failed(message)
                    .map(|_| RecoveryProgress::Pending)
            }
        }
    }

    fn recovery_failed(&mut self, message: String) -> Result<(), String> {
        self.recovery.stats.failed = self.recovery.stats.failed.saturating_add(1);
        self.recovery.state = RecoveryState::Failed(message.clone());
        Err(message)
    }

    fn rebuild_jobs(&mut self, renderer: &mut Renderer) -> Result<(), String> {
        let mut texture_seeds: Vec<(TextureKey, PreparedTexture, bool)> = Vec::new();
        let mut mesh_seeds: Vec<(String, Option<Digest>, Arc<dome_render::CookedMesh>)> =
            Vec::new();
        let mut environment_seeds: Vec<(String, Option<Digest>, bool, Arc<EnvironmentData>)> =
            Vec::new();
        let old_jobs = std::mem::take(&mut self.recovery.jobs);
        for job in old_jobs {
            match job {
                RecoveryJob::Texture {
                    key,
                    source,
                    write_ledger,
                    ..
                } => texture_seeds.push((key, *source, write_ledger)),
                RecoveryJob::Mesh {
                    id,
                    fingerprint,
                    cooked,
                    ..
                } => mesh_seeds.push((id, fingerprint, cooked)),
                RecoveryJob::Environment(job) => {
                    environment_seeds.push((job.id, job.fingerprint, job.capture, job.source))
                }
            }
        }
        let batch = self.batch.take();
        let salvaged = batch.map(|pending| pending.staging.salvage());
        self.worker.forget();
        self.drain();
        if let Some(Salvaged {
            textures,
            meshes,
            environments,
        }) = salvaged
        {
            for SalvagedTexture { key, source } in textures {
                texture_seeds.push((key, source, true));
            }
            for SalvagedMesh {
                id,
                fingerprint,
                cooked,
            } in meshes
            {
                mesh_seeds.push((id, Some(fingerprint), cooked));
            }
            for SalvagedEnvironment {
                id,
                fingerprint,
                capture,
                source,
            } in environments
            {
                environment_seeds.push((id, Some(fingerprint), capture, source));
            }
        }
        let mut texture_keys = BTreeSet::new();
        let mut jobs = VecDeque::new();
        for (key, source, write_ledger) in texture_seeds {
            if texture_keys.insert(key.clone()) {
                jobs.push_back(RecoveryJob::Texture {
                    key,
                    source: Box::new(source),
                    texture: None,
                    level: 0,
                    row: 0,
                    write_ledger,
                });
            }
        }
        let resident_textures: Vec<TextureKey> = self.textures.keys().cloned().collect();
        for key in resident_textures {
            if !texture_keys.insert(key.clone()) {
                continue;
            }
            if let Some(source) = self.texture_sources.get(&key).cloned() {
                jobs.push_back(RecoveryJob::Texture {
                    key,
                    source: Box::new(source),
                    texture: None,
                    level: 0,
                    row: 0,
                    write_ledger: false,
                });
            }
        }
        let mut mesh_ids = BTreeSet::new();
        for (id, fingerprint, cooked) in mesh_seeds {
            if mesh_ids.insert(id.clone()) {
                jobs.push_back(RecoveryJob::Mesh {
                    id,
                    fingerprint,
                    cooked,
                    mesh: None,
                });
            }
        }
        let mut resident_meshes: Vec<String> = self.meshes.keys().cloned().collect();
        resident_meshes.sort();
        for id in resident_meshes {
            if !mesh_ids.insert(id.clone()) {
                continue;
            }
            let Some(cooked) = self
                .meshes
                .get(&id)
                .and_then(|record| record.cooked.clone())
            else {
                continue;
            };
            jobs.push_back(RecoveryJob::Mesh {
                id,
                fingerprint: None,
                cooked,
                mesh: None,
            });
        }
        let mut environment_ids = BTreeSet::new();
        for (id, fingerprint, capture, source) in environment_seeds {
            if environment_ids.insert(id.clone()) {
                jobs.push_back(RecoveryJob::Environment(Box::new(EnvironmentJob {
                    id,
                    fingerprint,
                    capture,
                    source,
                    active: None,
                    completed_texels: 0,
                    finished: None,
                })));
            }
        }
        let mut resident_environments: Vec<String> =
            self.environment_sources.keys().cloned().collect();
        resident_environments.sort();
        for id in resident_environments {
            if !environment_ids.insert(id.clone()) {
                continue;
            }
            let Some(held) = self.environment_sources.get(&id) else {
                continue;
            };
            jobs.push_back(RecoveryJob::Environment(Box::new(EnvironmentJob {
                id,
                fingerprint: None,
                capture: held.capture,
                source: Arc::clone(&held.data),
                active: None,
                completed_texels: 0,
                finished: None,
            })));
        }
        self.textures.clear();
        self.previews.clear();
        for record in self.meshes.values_mut() {
            record.mesh = None;
        }
        self.environments.clear();
        self.retired.clear();
        self.fallback = None;
        self.samplers.clear();
        self.recovery.jobs = jobs;
        self.recovery.device = Some(renderer.device_identity());
        self.recovery.finished = 0;
        self.recovery.finalizing = false;
        Ok(())
    }

    fn advance_recovery(&mut self, renderer: &mut Renderer, budget: u64) -> Result<bool, String> {
        let has_mesh = self
            .recovery
            .jobs
            .iter()
            .any(|job| matches!(job, RecoveryJob::Mesh { .. }));
        let mesh_budget = if has_mesh {
            budget.saturating_div(2).max(u64::from(budget > 0))
        } else {
            0
        };
        if mesh_budget > 0 {
            renderer
                .progress_mesh_uploads(mesh_budget)
                .map_err(|failure| failure.to_string())?;
        }
        let mut remaining = budget.saturating_sub(mesh_budget);
        let mut waiting = 0usize;
        while let Some(mut job) = self.recovery.jobs.pop_front() {
            let total = self.recovery.jobs.len() + 1;
            match step_job(&mut job, renderer, &mut remaining) {
                Ok(Step::Done) => {
                    self.finish_recovery_job(renderer, job);
                    self.recovery.finished = self.recovery.finished.saturating_add(1);
                    waiting = 0;
                }
                Ok(Step::Again) => {
                    self.recovery.jobs.push_front(job);
                    waiting = 0;
                }
                Ok(Step::Pending) => {
                    self.recovery.jobs.push_front(job);
                    return Ok(false);
                }
                Ok(Step::Waiting) => {
                    self.recovery.jobs.push_back(job);
                    waiting += 1;
                    if waiting >= total {
                        break;
                    }
                }
                Err(message) => {
                    self.recovery.jobs.push_front(job);
                    return Err(message);
                }
            }
        }
        if !self.recovery.jobs.is_empty() {
            return Ok(false);
        }
        self.recovery.finalizing = true;
        self.ensure_fallback(renderer);
        if remaining == 0 {
            return Ok(false);
        }
        renderer
            .progress_mesh_uploads(remaining)
            .map_err(|failure| failure.to_string())?;
        let fallback = self.fallback_mesh();
        if !renderer.mesh_uploaded(fallback) {
            return Ok(false);
        }
        self.recover_materials(renderer)?;
        self.recovery.finalizing = false;
        Ok(true)
    }

    fn finish_recovery_job(&mut self, renderer: &mut Renderer, job: RecoveryJob) {
        match job {
            RecoveryJob::Texture {
                key,
                source,
                texture: Some(texture),
                write_ledger,
                ..
            } => {
                let source = *source;
                let footprint = texture_footprint(&texture);
                self.footprints.insert(key.clone(), footprint);
                self.texture_sources.insert(key.clone(), source.clone());
                if write_ledger {
                    self.ledger.insert(
                        Asset::Image,
                        key.0.clone(),
                        Entry::built(source.fingerprint),
                    );
                }
                self.textures.insert(key, texture);
                self.recovery.stats.textures = self.recovery.stats.textures.saturating_add(1);
            }
            RecoveryJob::Texture { texture: None, .. } => {
                unreachable!("a finished texture recovery holds its texture");
            }
            RecoveryJob::Mesh {
                id,
                fingerprint,
                cooked,
                mesh: Some(mesh),
            } => {
                if let Some(record) = self.meshes.get_mut(&id) {
                    record.mesh = Some(mesh);
                    record.cooked = Some(cooked);
                } else {
                    let positions: Arc<[[f32; 3]]> = Arc::from(
                        cooked
                            .vertices()
                            .iter()
                            .map(|vertex| vertex.position)
                            .collect::<Vec<_>>(),
                    );
                    let indices: Arc<[u32]> = Arc::from(cooked.shape_indices());
                    self.meshes.insert(
                        id.clone(),
                        MeshRecord {
                            mesh: Some(mesh),
                            positions,
                            indices,
                            cooked: Some(cooked),
                            shape: OnceLock::new(),
                        },
                    );
                }
                if let Some(fingerprint) = fingerprint {
                    self.ledger
                        .insert(Asset::Mesh, id, Entry::built(fingerprint));
                }
                self.recovery.stats.meshes = self.recovery.stats.meshes.saturating_add(1);
            }
            RecoveryJob::Mesh { mesh: None, .. } => {
                unreachable!("a finished mesh recovery holds its mesh");
            }
            RecoveryJob::Environment(job) => {
                let EnvironmentJob {
                    id,
                    fingerprint,
                    capture,
                    source,
                    active,
                    finished,
                    ..
                } = *job;
                let environment = match source.as_ref() {
                    EnvironmentData::Empty => {
                        let radiance = super::empty_texture(renderer, &id);
                        let panorama = super::empty_texture(renderer, &format!("{id}.panorama"));
                        let sampler = self.sampler(renderer, super::environment_sampler_desc());
                        Environment::new(radiance, panorama, sampler, 1, [Vec3::ZERO; 9])
                    }
                    EnvironmentData::Panorama(_) | EnvironmentData::Atmosphere(_) => {
                        let active = active.expect("a baked environment holds its active bake");
                        let baked = finished.expect("a finished environment bake holds its result");
                        renderer.note_bake_resume();
                        self.recovery.stats.bakes_resumed =
                            self.recovery.stats.bakes_resumed.saturating_add(1);
                        let mut environment = Environment::new(
                            baked.radiance,
                            active.panorama,
                            active.sampler,
                            baked.levels,
                            baked.irradiance,
                        );
                        if let Some(atmosphere) = active.atmosphere {
                            environment = environment
                                .lit(atmosphere.sun_intensity, true)
                                .air(atmosphere);
                        }
                        environment
                    }
                };
                self.environment_sources.insert(
                    id.clone(),
                    EnvironmentSource {
                        capture,
                        data: Arc::clone(&source),
                    },
                );
                self.environments.insert(
                    id.clone(),
                    EnvironmentRecord {
                        capture,
                        environment,
                    },
                );
                if let Some(fingerprint) = fingerprint {
                    self.ledger
                        .insert(Asset::Environment, id, Entry::built(fingerprint));
                }
                self.recovery.stats.environments =
                    self.recovery.stats.environments.saturating_add(1);
            }
        }
    }

    fn recover_materials(&mut self, renderer: &mut Renderer) -> Result<(), String> {
        let descriptors = self.descriptors.clone();
        let textures = self.textures.clone();
        let (srgb, linear) = {
            let fallback = self.fallback();
            (fallback.srgb.clone(), fallback.linear.clone())
        };
        let mut samplers = std::mem::take(&mut self.samplers);
        let mut ids = self.materials.keys().cloned().collect::<Vec<_>>();
        ids.sort();
        let mut prepared = Vec::with_capacity(ids.len());
        for id in ids {
            let record = self
                .materials
                .get(&id)
                .ok_or_else(|| format!("the recovered material {id} stays held"))?;
            let desc = super::stage::describe_material(
                &record.entry,
                &descriptors,
                |image, color| {
                    textures
                        .get(&super::work::texture_key(image, color))
                        .cloned()
                },
                (&srgb, &linear),
                |described| match samplers.get(&described) {
                    Some(sampler) => sampler.clone(),
                    None => {
                        let sampler = renderer.sampler(described);
                        samplers.insert(described, sampler.clone());
                        sampler
                    }
                },
            )
            .map_err(|message| format!("the recovered material {id} describes: {message}"))?;
            prepared.push((id, desc));
        }
        for (id, desc) in prepared {
            let handle = renderer.material(desc);
            let record = self
                .materials
                .get_mut(&id)
                .ok_or_else(|| format!("the recovered material {id} stays held"))?;
            record.handle = handle;
        }
        self.samplers = samplers;
        Ok(())
    }
}

fn step_job(
    job: &mut RecoveryJob,
    renderer: &mut Renderer,
    remaining: &mut u64,
) -> Result<Step, String> {
    match job {
        RecoveryJob::Texture {
            source,
            texture,
            level,
            row,
            ..
        } => {
            if texture.is_none() {
                let mut usages = TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST;
                if source.generate_mips {
                    usages |= TextureUsages::RENDER_ATTACHMENT;
                }
                *texture = Some(renderer.texture(
                    &source.key.0,
                    source.width,
                    source.height,
                    source.mip_levels,
                    source.format,
                    usages,
                ));
                *level = 0;
                *row = 0;
            }
            let held = texture
                .as_ref()
                .expect("a resumed texture recovery holds its texture");
            loop {
                if *level >= source.uploaded_levels() {
                    if source.generate_mips {
                        renderer
                            .generate_mips(held)
                            .map_err(|failure| failure.to_string())?;
                    }
                    return Ok(Step::Done);
                }
                let rows = held.level_row_count(*level);
                let row_bytes = held.level_row_bytes(*level);
                let count = ((*remaining) / row_bytes)
                    .max(1)
                    .min(u64::from(rows - *row)) as u32;
                let start = (u64::from(*row) * row_bytes) as usize;
                let end = start + (u64::from(count) * row_bytes) as usize;
                renderer.write_texture_rows(
                    held,
                    *level,
                    *row,
                    count,
                    &source.level(*level)[start..end],
                );
                *remaining = remaining.saturating_sub(u64::from(count) * row_bytes);
                *row += count;
                if *row == rows {
                    *level += 1;
                    *row = 0;
                }
                if *remaining == 0 {
                    return Ok(Step::Pending);
                }
            }
        }
        RecoveryJob::Mesh { cooked, mesh, .. } => {
            if mesh.is_none() {
                let uploaded = renderer
                    .upload_mesh(cooked)
                    .map_err(|failure| failure.to_string())?;
                *mesh = Some(uploaded);
            }
            let held = mesh
                .as_ref()
                .expect("a staged mesh recovery holds its mesh");
            if renderer.mesh_uploaded(*held) {
                Ok(Step::Done)
            } else {
                Ok(Step::Waiting)
            }
        }
        RecoveryJob::Environment(job) => {
            let EnvironmentJob {
                id,
                source,
                active,
                completed_texels,
                finished,
                ..
            } = job.as_mut();
            if active.is_none() {
                match source.as_ref() {
                    EnvironmentData::Empty => return Ok(Step::Done),
                    EnvironmentData::Panorama(panorama) => {
                        let texture = panorama.texture(renderer, id);
                        let sampler = renderer.sampler(super::environment_sampler_desc());
                        let request = renderer.bake(&texture, &sampler);
                        *active = Some(ActiveEnvironment {
                            request,
                            panorama: texture,
                            sampler,
                            atmosphere: None,
                        });
                    }
                    EnvironmentData::Atmosphere(atmosphere) => {
                        let panoramas = renderer
                            .atmosphere(atmosphere)
                            .map_err(|failure| failure.to_string())?;
                        let sampler = renderer.sampler(super::environment_sampler_desc());
                        let request = renderer.bake(&panoramas.radiance, &sampler);
                        *active = Some(ActiveEnvironment {
                            request,
                            panorama: panoramas.background,
                            sampler,
                            atmosphere: Some(*atmosphere),
                        });
                    }
                }
            }
            let held = active
                .as_mut()
                .expect("a baking environment holds its bake");
            let cap = (*remaining).min(u64::from(u32::MAX)).max(1) as u32;
            match renderer.take_baked_within(&mut held.request, cap) {
                Ok((Some(baked), consumed)) => {
                    *completed_texels = completed_texels.saturating_add(consumed);
                    *remaining = remaining.saturating_sub(u64::from(consumed).saturating_mul(4));
                    *finished = Some(baked);
                    Ok(Step::Done)
                }
                Ok((None, consumed)) => {
                    *completed_texels = completed_texels.saturating_add(consumed);
                    *remaining = remaining.saturating_sub(u64::from(consumed).saturating_mul(4));
                    if consumed == 0 {
                        Ok(Step::Waiting)
                    } else if *remaining == 0 {
                        Ok(Step::Pending)
                    } else {
                        Ok(Step::Again)
                    }
                }
                Err(failure) => {
                    *active = None;
                    *completed_texels = 0;
                    *finished = None;
                    Err(failure.to_string())
                }
            }
        }
    }
}
