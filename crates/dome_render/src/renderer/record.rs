use super::*;
use crate::camera::Camera;
use crate::environment::Environment;

pub(super) struct FrameRecord<'a> {
    pub(super) texture: &'a Texture,
    pub(super) render_width: u32,
    pub(super) render_height: u32,
    pub(super) clear: [f32; 4],
    pub(super) view: &'a View,
    pub(super) cluster: &'a View,
    pub(super) eye: Vec3,
    pub(super) forward: Vec3,
    pub(super) camera: Camera,
    pub(super) transform: Transform,
    pub(super) light: crate::light::DirectionalLight,
    pub(super) light_transform: Transform,
    pub(super) environment: Option<&'a Environment>,
    pub(super) environment_transform: Transform,
    pub(super) vertical: f32,
    pub(super) aspect: f32,
    pub(super) point_lights: &'a [PointLightRecord],
    pub(super) probe_count: u32,
    pub(super) total: u32,
    pub(super) highlight: u32,
    pub(super) world: &'a World,
}

pub(super) struct FrameShared {
    pub(super) travel: Travel,
    pub(super) sky: bool,
    pub(super) cluster_bytes: u64,
    pub(super) cluster_counts_bytes: u64,
    pub(super) cluster_x: u32,
    pub(super) cluster_y: u32,
    pub(super) cluster_view: ViewRecord,
    pub(super) cascades: [Cascade; CASCADE_COUNT as usize],
    pub(super) shadow_atlas: ShadowAtlas,
}

impl Renderer {
    pub(super) fn record(&mut self, frame: FrameRecord<'_>) -> FrameShared {
        let FrameRecord {
            texture,
            render_width,
            render_height,
            clear,
            view,
            cluster,
            eye,
            forward,
            camera,
            transform,
            light,
            light_transform,
            environment,
            environment_transform,
            vertical,
            aspect,
            point_lights,
            probe_count,
            total,
            highlight,
            world,
        } = frame;
        let _ = clear;
        let travel = Travel::of(light_transform);
        let keys: [Option<CascadeKey>; CASCADE_COUNT as usize] =
            std::array::from_fn(|at| self.cascade_shadows.key(at));
        let (cascades, shadow_atlas) = shadow::cascades(
            Sight {
                camera,
                transform,
                aspect,
            },
            light,
            &travel,
            render_height,
            self.device.limits().max_texture_dimension_2d,
            &keys,
        );
        let cascade_hzb_levels = self.cascade_hzb_levels(&cascades, vertical);
        let direction = travel.direction();
        let radiance = light.color * light.intensity;
        let hzb_levels = if total == 0 {
            0u32
        } else {
            self.ensure_hzb(render_width, render_height, vertical);
            let hzb = self
                .hzb
                .as_ref()
                .expect("a rendered frame owns its depth pyramid");
            hzb.levels()
        };
        let cluster_x = render_width.div_ceil(LIGHT_TILE);
        let cluster_y = render_height.div_ceil(LIGHT_TILE);
        let cluster_count = cluster_x * cluster_y * LIGHT_SLICES;
        let cluster_bytes = u64::from(cluster_count) * CLUSTER_BYTES;
        let cluster_counts_bytes = u64::from(cluster_count) * WORD_BYTES;
        assert!(
            cluster_bytes <= self.device.limits().max_storage_buffer_binding_size,
            "a {} by {} frame of {cluster_bytes} cluster bytes outruns the device storage binding",
            render_width,
            render_height,
        );
        assert!(
            cluster_x * cluster_y <= self.device.limits().max_compute_workgroups_per_dimension,
            "a {} by {} frame dispatches {} light tiles beyond the device grid",
            render_width,
            render_height,
            cluster_x * cluster_y,
        );
        let point_bytes =
            (u64::from(point_lights.len() as u32) * POINT_LIGHT_BYTES).max(POINT_LIGHT_BYTES);
        self.point_light.fit(&self.device, &self.queue, point_bytes);
        self.point_light
            .buffer()
            .write(&self.queue, bytemuck::cast_slice(point_lights));
        if self
            .cluster_counts
            .fit(&self.device, &self.queue, cluster_counts_bytes)
        {
            self.cluster = None;
        }
        if self
            .cluster_ranges
            .fit(&self.device, &self.queue, cluster_bytes)
        {
            self.cluster = None;
        }
        let palette_base = self.palettes.base();
        let main_view = record_of_main_view(
            view,
            total,
            eye,
            forward,
            palette_base,
            camera,
            Screen {
                width: render_width,
                height: render_height,
                vertical,
                hzb_levels,
                cluster_x,
                cluster_y,
                point_lights: point_lights.len() as u32,
                cluster_offset: 0,
                highlight,
            },
        );
        let depth_hzb = self
            .history
            .filter(|_| self.hzb.as_ref().is_some_and(crate::hzb::Hzb::ready));
        let depth_view = if total == 0 {
            ViewRecord {
                hzb_levels: 0,
                ..main_view
            }
        } else {
            record_of_depth_view(main_view, depth_hzb)
        };
        self.history = (total != 0).then_some(main_view);
        let cluster_view = ViewRecord {
            hzb_levels: 0,
            instances: 0,
            palette_base: 0,
            highlight: NO_HIGHLIGHT,
            ..record_of_main_view(
                cluster,
                total,
                eye,
                forward,
                palette_base,
                camera,
                Screen {
                    width: render_width,
                    height: render_height,
                    vertical,
                    hzb_levels: 0,
                    cluster_x,
                    cluster_y,
                    point_lights: point_lights.len() as u32,
                    cluster_offset: 0,
                    highlight,
                },
            )
        };
        self.views.write(
            &self.queue,
            bytemuck::cast_slice(&[main_view, depth_view, cluster_view]),
        );
        let shadow_views: [ViewRecord; (PHASES * CASCADE_COUNT) as usize] =
            std::array::from_fn(|at| {
                let at = at as u32;
                let cascade = at % CASCADE_COUNT;
                let held = record_of_view(
                    &View::of(cascades[cascade as usize].clip),
                    total,
                    Vec3::ZERO,
                    Vec3::Z,
                    palette_base,
                );
                match Phase::of(at) {
                    Phase::Occluder => ViewRecord {
                        occluder: cascades[cascade as usize].occluder,
                        ..held
                    },
                    Phase::Remainder => ViewRecord {
                        hzb_levels: cascade_hzb_levels[cascade as usize],
                        view_width: cascades[cascade as usize].side as f32,
                        view_height: cascades[cascade as usize].side as f32,
                        vertical,
                        occluder: cascades[cascade as usize].occluder,
                        ..held
                    },
                }
            });
        self.shadow_views
            .write(&self.queue, bytemuck::cast_slice(&shadow_views));
        let cascade_records: [CascadeRecord; CASCADE_COUNT as usize] =
            std::array::from_fn(|at| record_of_cascade(&cascades[at]));
        self.cascades
            .write(&self.queue, bytemuck::cast_slice(&cascade_records));
        let irradiance = environment.map_or([Vec3::ZERO; 9], |held| held.irradiance);
        let intensity = environment.map_or(0.0, |held| held.intensity);
        let levels = environment.map_or(0.0, |held| (held.levels - 1) as f32);
        let (rayleigh, mie, absorption) = environment
            .and_then(|held| held.atmosphere)
            .map_or((Vec3::ZERO, Vec3::ZERO, Vec3::ZERO), |held| {
                held.extinction()
            });
        let environment_rotation =
            Mat4::from_quat(environment_transform.rotation.normalize().inverse());
        self.light.write(
            &self.queue,
            bytemuck::bytes_of(&LightRecord {
                direction: direction_record(direction),
                radiance: vector(radiance.extend(0.0)),
                irradiance0: vector(irradiance[0].extend(0.0)),
                irradiance1: vector(irradiance[1].extend(0.0)),
                irradiance2: vector(irradiance[2].extend(0.0)),
                irradiance3: vector(irradiance[3].extend(0.0)),
                irradiance4: vector(irradiance[4].extend(0.0)),
                irradiance5: vector(irradiance[5].extend(0.0)),
                irradiance6: vector(irradiance[6].extend(0.0)),
                irradiance7: vector(irradiance[7].extend(0.0)),
                irradiance8: vector(irradiance[8].extend(0.0)),
                environment0: vector(environment_rotation.col(0)),
                environment1: vector(environment_rotation.col(1)),
                environment2: vector(environment_rotation.col(2)),
                rayleigh: vector(rayleigh.extend(0.0)),
                mie: vector(mie.extend(0.0)),
                absorption: vector(absorption.extend(0.0)),
                intensity,
                levels,
                vertical,
                probes: probe_count,
                pad0: 0,
                pad1: 0,
                pad2: 0,
                pad3: 0,
            }),
        );
        let sky = environment.filter(|held| held.background);
        if let Some(held) = sky {
            let inverse = view.clip.inverse();
            self.sky_record.write(
                &self.queue,
                bytemuck::bytes_of(&SkyRecord {
                    inverse0: vector(inverse.col(0)),
                    inverse1: vector(inverse.col(1)),
                    inverse2: vector(inverse.col(2)),
                    inverse3: vector(inverse.col(3)),
                    eye: vector(eye.extend(0.0)),
                    environment0: vector(environment_rotation.col(0)),
                    environment1: vector(environment_rotation.col(1)),
                    environment2: vector(environment_rotation.col(2)),
                    intensity: held.intensity,
                    pad0: 0,
                    pad1: 0,
                    pad2: 0,
                }),
            );
        }
        self.post.ensure(
            &self.device,
            &self.queue,
            render_width,
            render_height,
            texture.width(),
            texture.height(),
        );
        self.transparency.ensure(
            &self.device,
            &self.queue,
            render_width,
            render_height,
            camera.far / (camera.near - camera.far),
            camera.near,
        );
        self.transparency.adapt(&self.device, &self.queue);
        self.captures.adapt(&self.device, &self.queue);
        let debug = world.resource::<Lines>().filter(|lines| !lines.is_empty());
        let line_segments = debug.map_or(0, Lines::len);
        self.line_group = None;
        if let Some(lines) = debug {
            let bytes = line_segments as u64 * DEBUG_LINE_BYTES;
            self.line_records.fit(&self.device, &self.queue, bytes);
            self.line_staging.clear();
            self.line_staging
                .extend(lines.lines().iter().map(|line| DebugLineRecord {
                    start: vector(line.start.extend(1.0)),
                    end: vector(line.end.extend(1.0)),
                    color: vector(line.color),
                }));
            self.line_records
                .buffer()
                .write(&self.queue, bytemuck::cast_slice(&self.line_staging));
            self.line_group = Some(self.line_group(bytes));
        }
        self.line_vertices = line_segments as u32 * crate::abi::LINE_VERTICES;
        FrameShared {
            travel,
            sky: sky.is_some(),
            cluster_bytes,
            cluster_counts_bytes,
            cluster_x,
            cluster_y,
            cluster_view,
            cascades,
            shadow_atlas,
        }
    }
}
