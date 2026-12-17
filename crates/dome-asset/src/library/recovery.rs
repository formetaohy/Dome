use super::work::{EnvironmentData, TextureKey};
use super::{EnvironmentRecord, Library, texture_footprint};
use dome_render::{Environment, Renderer, TextureUsages};
use std::collections::VecDeque;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum RecoveryState {
    #[default]
    Idle,
    Recovered,
    Failed(String),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RecoveryStats {
    pub attempts: u64,
    pub completed: u64,
    pub failed: u64,
    pub resumed: u64,
    pub textures: u64,
    pub meshes: u64,
    pub environments: u64,
    pub bakes_resumed: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum RecoveryJob {
    Texture {
        key: TextureKey,
        level: u32,
        row: u32,
    },
    Mesh {
        id: String,
    },
    Environment {
        id: String,
    },
}

#[derive(Default)]
pub(super) struct Recovery {
    state: RecoveryState,
    stats: RecoveryStats,
    jobs: VecDeque<RecoveryJob>,
}

impl Recovery {
    pub(super) fn state(&self) -> RecoveryState {
        self.state.clone()
    }

    pub(super) fn stats(&self) -> RecoveryStats {
        self.stats
    }

    pub(super) fn pending(&self) -> usize {
        self.jobs.len()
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

    pub fn recover(&mut self, renderer: &mut Renderer) -> Result<(), String> {
        self.recovery.stats.attempts = self.recovery.stats.attempts.saturating_add(1);
        if matches!(self.recovery.state, RecoveryState::Failed(_)) {
            self.recovery.stats.resumed = self.recovery.stats.resumed.saturating_add(1);
        }
        if renderer.device_lost() {
            return self.recovery_failed(String::from(
                "the graphics device is lost before the asset recovery starts",
            ));
        }
        self.recovery.state = RecoveryState::Idle;
        self.batch = None;
        self.worker.forget();
        self.retired.clear();
        self.fallback = None;
        self.samplers.clear();
        let resident_keys = self.textures.keys().cloned().collect::<Vec<TextureKey>>();
        self.textures.clear();
        for record in self.meshes.values_mut() {
            record.mesh = None;
        }
        self.environments.clear();
        self.recovery.jobs.clear();
        for key in resident_keys {
            if self.texture_sources.contains_key(&key) {
                self.recovery.jobs.push_back(RecoveryJob::Texture {
                    key,
                    level: 0,
                    row: 0,
                });
            }
        }
        let mut mesh_ids = self
            .meshes
            .iter()
            .filter_map(|(id, record)| record.cooked.as_ref().map(|_| id.clone()))
            .collect::<Vec<_>>();
        mesh_ids.sort();
        for id in mesh_ids {
            self.recovery.jobs.push_back(RecoveryJob::Mesh { id });
        }
        let mut environment_ids = self.environment_sources.keys().cloned().collect::<Vec<_>>();
        environment_ids.sort();
        for id in environment_ids {
            self.recovery
                .jobs
                .push_back(RecoveryJob::Environment { id });
        }
        self.ensure_fallback(renderer);
        while let Some(job) = self.recovery.jobs.front().cloned() {
            if renderer.device_lost() {
                return self.recovery_failed(String::from(
                    "the graphics device is lost during asset recovery",
                ));
            }
            let outcome = match job {
                RecoveryJob::Texture { key, level, row } => {
                    self.recover_texture(renderer, key, level, row)
                }
                RecoveryJob::Mesh { id } => self.recover_mesh(renderer, id),
                RecoveryJob::Environment { id } => self.recover_environment(renderer, id),
            };
            if let Err(message) = outcome {
                return self.recovery_failed(message);
            }
            self.recovery.jobs.pop_front();
        }
        renderer.progress_mesh_uploads(u64::MAX);
        if renderer.device_lost() {
            return self.recovery_failed(String::from(
                "the graphics device is lost during asset recovery",
            ));
        }
        let unuploaded = self.meshes.iter().any(|(_, record)| {
            record
                .mesh
                .is_some_and(|mesh| !renderer.mesh_uploaded(mesh))
        });
        if unuploaded {
            return self
                .recovery_failed(String::from("an asset recovery leaves a mesh unpublished"));
        }
        if let Err(message) = self.recover_materials(renderer) {
            return self.recovery_failed(message);
        }
        self.recovery.stats.completed = self.recovery.stats.completed.saturating_add(1);
        self.recovery.state = RecoveryState::Recovered;
        Ok(())
    }

    fn recovery_failed(&mut self, message: String) -> Result<(), String> {
        self.recovery.stats.failed = self.recovery.stats.failed.saturating_add(1);
        self.recovery.state = RecoveryState::Failed(message.clone());
        Err(message)
    }

    fn recover_texture(
        &mut self,
        renderer: &Renderer,
        key: TextureKey,
        _level: u32,
        _row: u32,
    ) -> Result<(), String> {
        let source =
            self.texture_sources.get(&key).cloned().ok_or_else(|| {
                format!("the recovered texture {} holds no prepared source", key.0)
            })?;
        let mut usages = TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST;
        if source.generate_mips {
            usages |= TextureUsages::RENDER_ATTACHMENT;
        }
        let texture = renderer.texture(
            &key.0,
            source.width,
            source.height,
            source.mip_levels,
            source.format,
            usages,
        );
        for level in 0..source.uploaded_levels() {
            let rows = texture.level_row_count(level);
            let row_bytes = texture.level_row_bytes(level);
            let length = (u64::from(rows) * row_bytes) as usize;
            let data = source.level(level).get(..length).ok_or_else(|| {
                format!("the recovered texture {} truncates level {level}", key.0)
            })?;
            renderer.write_texture_rows(&texture, level, 0, rows, data);
        }
        if source.generate_mips {
            renderer.generate_mips(&texture);
        }
        let footprint = texture_footprint(&texture);
        self.footprints.insert(key.clone(), footprint);
        self.textures.insert(key, texture);
        self.recovery.stats.textures = self.recovery.stats.textures.saturating_add(1);
        Ok(())
    }

    fn recover_mesh(&mut self, renderer: &mut Renderer, id: String) -> Result<(), String> {
        let cooked = self
            .meshes
            .get(&id)
            .and_then(|record| record.cooked.clone())
            .ok_or_else(|| format!("the recovered mesh {id} holds no cooked geometry"))?;
        let mesh = renderer
            .upload_mesh(&cooked)
            .map_err(|error| format!("the recovered mesh {id} uploads: {error}"))?;
        self.meshes
            .get_mut(&id)
            .ok_or_else(|| format!("the recovered mesh {id} stays held"))?
            .mesh = Some(mesh);
        self.recovery.stats.meshes = self.recovery.stats.meshes.saturating_add(1);
        Ok(())
    }

    fn recover_environment(&mut self, renderer: &mut Renderer, id: String) -> Result<(), String> {
        let source = self
            .environment_sources
            .get(&id)
            .map(|held| (held.capture, held.data.clone()))
            .ok_or_else(|| format!("the recovered environment {id} holds no source"))?;
        let (capture, data) = source;
        let sampler = self.sampler(renderer, super::environment_sampler_desc());
        let (environment, baked) = match data.as_ref() {
            EnvironmentData::Empty => {
                let radiance = super::empty_texture(renderer, &id);
                let panorama = super::empty_texture(renderer, &format!("{id}.panorama"));
                (
                    EnvironmentRecord {
                        capture,
                        environment: Environment::new(
                            radiance,
                            panorama,
                            sampler,
                            1,
                            [dome_math::Vec3::ZERO; 9],
                        ),
                    },
                    false,
                )
            }
            EnvironmentData::Panorama(panorama) => {
                let texture = panorama.texture(renderer, &id);
                let request = renderer.bake(&texture, &sampler);
                let baked = renderer
                    .wait_baked(request)
                    .map_err(|failure| failure.to_string())?;
                let environment = Environment::new(
                    baked.radiance,
                    texture,
                    sampler,
                    baked.levels,
                    baked.irradiance,
                );
                (
                    EnvironmentRecord {
                        capture,
                        environment,
                    },
                    true,
                )
            }
            EnvironmentData::Atmosphere(atmosphere) => {
                let panoramas = renderer
                    .atmosphere(atmosphere)
                    .map_err(|failure| failure.to_string())?;
                let request = renderer.bake(&panoramas.radiance, &sampler);
                let baked = renderer
                    .wait_baked(request)
                    .map_err(|failure| failure.to_string())?;
                let environment = Environment::new(
                    baked.radiance,
                    panoramas.background,
                    sampler,
                    baked.levels,
                    baked.irradiance,
                )
                .lit(atmosphere.sun_intensity, true)
                .air(*atmosphere);
                (
                    EnvironmentRecord {
                        capture: false,
                        environment,
                    },
                    true,
                )
            }
        };
        if baked {
            renderer.note_bake_resume();
            self.recovery.stats.bakes_resumed = self.recovery.stats.bakes_resumed.saturating_add(1);
        }
        self.recovery.stats.environments = self.recovery.stats.environments.saturating_add(1);
        self.environments.insert(id, environment);
        Ok(())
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
