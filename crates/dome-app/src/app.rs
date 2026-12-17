use crate::event::{GameEvent, GameEvents};
use crate::journal::{Journal, JournalStep, state_digest};
use crate::pick::{PickEvent, PickPhase, PointerPicks};
use crate::time::Time;
use crate::views::{PlannedView, plan as plan_views, route_pick};
use dome_asset::{Change, Library, WaitOutcome, Watch};
use dome_audio::Audio;
use dome_ecs::{
    Access, Entity, Schedule, System, World, WorldView, capture, propagate, propagate_step,
};
use dome_gpu::{
    Gpu, GpuCondition, GpuEventCursor, GpuFailure, GpuRequest, GpuUnavailable, Readbacks,
    Submission, Surface, SurfaceFrame, Texture, TextureFormat, TextureUsages,
};
use dome_math::{Transform, Vec2, Vec3};
use dome_render::{Camera, FrameStats, Lines, Pick, Renderer, Target};
use dome_scene::{Changed, Scene, ViewLayout};
use dome_schema::{Registry, SceneSync, WriteScript};
use dome_time::{Elapsed, Span, Step};
use dome_window::{
    Event, Flow, FrameEdges, Handler, Input, MouseButton, Waker, Window, WindowConfig,
    run as run_window,
};
use std::num::NonZeroU32;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

fn stats_line(stats: &FrameStats, starved: u64, resident_mb: f64) -> String {
    let mut line = format!(
        "frame {} {}x{} gpu {:.2}ms batches {} starved {} | main {} | depth {} | shadow {} | capture {} | lights {} | oit {} dropped | capture overflow {} dropped | calibration cone {}/{:.5} refl {} grace {}/{} step {:.4}/{} lod {}/{}/{}/{} irr {} texels {} windows {} levels {} jobs assets {:.1}MB resident memory {}",
        stats.frame,
        stats.width,
        stats.height,
        stats.gpu_seconds() * 1e3,
        stats.batches,
        starved,
        stats.main,
        stats.depth,
        stats.shadow,
        stats.capture,
        stats.lights,
        stats.transparency,
        stats.capture_overflow,
        match stats.spot_cone_gap {
            Some(gap) => format!("{gap:.4}"),
            None => String::from("-"),
        },
        stats.spot_cone_tolerance,
        match stats.reflection_gain {
            Some(gain) => format!("{}g {gain:.4}", stats.reflection_generations),
            None => format!("{}g -", stats.reflection_generations),
        },
        stats.cascade_grace,
        stats.point_grace,
        stats.ssao_step,
        stats.temporal_samples,
        stats.lod_counts[0],
        stats.lod_counts[1],
        stats.lod_counts[2],
        stats.lod_counts[3],
        stats.irradiance_texels,
        stats.irradiance_windows,
        stats.prefilter_levels,
        stats.bake_jobs,
        resident_mb,
        stats.memory,
    );
    for pass in &stats.passes {
        line.push_str(&format!(" {} {:.2}ms", pass.label, pass.seconds * 1e3));
    }
    line
}

#[derive(Clone)]
pub struct SceneConfig {
    pub path: PathBuf,
    pub root: PathBuf,
}

pub struct AppConfig {
    pub window: WindowConfig,
    pub gpu: GpuRequest,
    pub fixed_hz: f64,
    pub max_fixed_steps: NonZeroU32,
    pub scene: Option<SceneConfig>,
    pub audio: bool,
    pub debug: bool,
    pub stats: bool,
    pub shadow_grace: Option<u8>,
    pub cascade_grace: Option<u8>,
    pub point_grace: Option<u8>,
    pub record: Option<PathBuf>,
    pub replay: Option<PathBuf>,
    pub writes: Option<PathBuf>,
    pub registry: Arc<Registry>,
    pub views: Option<ViewLayout>,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            window: WindowConfig::default(),
            gpu: GpuRequest::default(),
            fixed_hz: 60.0,
            max_fixed_steps: NonZeroU32::new(8).expect("an application steps a fixed system"),
            scene: None,
            audio: true,
            debug: false,
            stats: false,
            shadow_grace: None,
            cascade_grace: None,
            point_grace: None,
            record: None,
            replay: None,
            writes: None,
            registry: Arc::new(Registry::default()),
            views: None,
        }
    }
}

pub struct HeadlessConfig {
    pub width: u32,
    pub height: u32,
    pub frames: Option<u64>,
    pub realtime: bool,
    pub screenshot: bool,
    pub asset_timeout: Duration,
    pub frame_delta: Option<Elapsed>,
}

impl Default for HeadlessConfig {
    fn default() -> Self {
        Self {
            width: 1280,
            height: 720,
            frames: None,
            realtime: false,
            screenshot: false,
            asset_timeout: ASSET_TIMEOUT,
            frame_delta: None,
        }
    }
}

pub struct Exit;

#[derive(Clone, Copy)]
struct AssetLoad {
    blocking: bool,
    timeout: Duration,
}

pub struct ClearColor(pub [f32; 4]);

impl Default for ClearColor {
    fn default() -> Self {
        Self([0.02, 0.02, 0.03, 1.0])
    }
}

type Startup = Box<dyn Fn(&mut World, &mut Renderer)>;
type Observer = Box<dyn Fn(&mut World, Change)>;
type ObserveSection = Box<dyn Fn(&World) -> dome_toml::Toml>;
type PickObserver = Box<dyn Fn(&mut World, Pick)>;
type PickEventObserver = Box<dyn Fn(&mut World, PickEvent)>;

struct PendingPick {
    phase: PickPhase,
    source: dome_window::PointerSource,
    view: usize,
    position: [f32; 2],
}

pub struct App {
    world: World,
    fixed: Schedule,
    update: Schedule,
    startup: Vec<Startup>,
    reloads: Vec<Observer>,
    observe_sections: Vec<(&'static str, ObserveSection)>,
    pick_observers: Vec<PickObserver>,
    pick_event_observers: Vec<PickEventObserver>,
    pointers: PointerPicks,
    pick_inflight: std::collections::HashMap<u64, PendingPick>,
    pick_tag: u64,
    config: AppConfig,
    journal: Journal,
    replay: Option<Journal>,
    writes: Option<WriteScript>,
    replayed: usize,
    fixed_step: Step,
    wake: Option<Waker>,
    session: Option<Session>,
    live: Option<LiveScene>,
    reload: Option<String>,
    started: bool,
    headless: bool,
    startup_pending: bool,
    occluded: bool,
    loading_camera: Option<Entity>,
}

enum Presentation {
    Window(Box<Surface>),
    Offscreen(Box<Texture>),
}

struct Session {
    context: Gpu,
    events: GpuEventCursor,
    presentation: Presentation,
    renderer: Renderer,
    shot: Option<Texture>,
    shot_readback: Readbacks,
    width: u32,
    height: u32,
    format: TextureFormat,
}

struct GpuHealth<'a> {
    context: &'a Gpu,
    events: &'a GpuEventCursor,
}

impl GpuHealth<'_> {
    fn unhealthy(&self) -> bool {
        self.context.poll_events();
        self.events.unhealthy()
    }
}

const ASSET_UPLOAD_BYTES: u64 = 8 << 20;
const ASSET_TIMEOUT: Duration = Duration::from_secs(30);
const RECOVERY_POLL: Duration = Duration::from_millis(2);
const SKIPPED_FRAME_POLL: Duration = Duration::from_millis(2);

struct LiveScene {
    path: PathBuf,
    root: PathBuf,
    scene: Arc<Scene>,
    assets: Library,
    sync: SceneSync,
    watch: Watch,
    messages: Vec<String>,
    wanted: Option<Arc<Scene>>,
    requested: Option<Arc<Scene>>,
    deadline: Option<Instant>,
    abandoned: bool,
    dirty: Vec<PathBuf>,
    changed_asset: bool,
    renew: bool,
    change: Change,
    recovering: bool,
    loader: crate::scene_loader::SceneLoader,
    scene_pending: bool,
}

struct Reload {
    renew: bool,
    error: Option<String>,
}

impl LiveScene {
    fn new(
        file: SceneConfig,
        registry: &Arc<Registry>,
        renderer: &mut Renderer,
        health: &GpuHealth<'_>,
        world: &mut World,
        load: AssetLoad,
        wake: impl Fn() + Send + Sync + 'static,
    ) -> Result<Self, String> {
        let scene = Arc::new(Scene::load(
            &file.path,
            file.root.clone(),
            registry.clone(),
        )?);
        let mut assets = Library::with_cache(
            &file.root,
            renderer.max_texture_side(),
            renderer.texture_compression(),
        );
        let mut sync = SceneSync::new(registry.clone());
        let mut messages = Vec::new();
        let (wanted, requested, deadline) = if load.blocking {
            let outcome = assets.refresh(
                Arc::clone(&scene),
                renderer,
                ASSET_UPLOAD_BYTES,
                Instant::now() + load.timeout,
                || health.unhealthy(),
            );
            match outcome {
                WaitOutcome::Ready(refresh) => {
                    if !refresh.errors.is_empty() {
                        messages.push(refresh.message());
                    }
                    sync.sync(&scene, world, &assets, &Changed::none());
                    assets.retire(renderer);
                    (None, None, None)
                }
                WaitOutcome::Timeout => {
                    return Err(format!(
                        "the scene {} loads its assets within {:?}",
                        file.path.display(),
                        load.timeout,
                    ));
                }
                WaitOutcome::Cancelled => {
                    (Some(Arc::clone(&scene)), Some(Arc::clone(&scene)), None)
                }
            }
        } else {
            assert!(
                assets.request(Arc::clone(&scene), &[]),
                "a new library loads its scene"
            );
            (
                Some(Arc::clone(&scene)),
                Some(Arc::clone(&scene)),
                Some(Instant::now() + load.timeout),
            )
        };
        let watch = Watch::new(&file.path, &scene, wake);
        Ok(Self {
            path: file.path,
            root: file.root,
            scene,
            assets,
            sync,
            watch,
            messages,
            wanted,
            requested,
            deadline,
            abandoned: false,
            dirty: Vec::new(),
            changed_asset: false,
            renew: false,
            change: Change::default(),
            recovering: false,
            loader: crate::scene_loader::SceneLoader::new(),
            scene_pending: false,
        })
    }

    fn unload(&mut self, renderer: &Renderer) {
        self.assets = Library::with_cache(
            &self.root,
            renderer.max_texture_side(),
            renderer.texture_compression(),
        );
        self.sync.invalidate();
        self.wanted = None;
        self.requested = None;
        self.deadline = None;
        self.abandoned = false;
        self.dirty.clear();
        self.changed_asset = false;
        self.loader.cancel();
        self.scene_pending = false;
    }

    fn recover(
        &mut self,
        renderer: &mut Renderer,
        world: &mut World,
        load: AssetLoad,
    ) -> Result<(), String> {
        let _ = (world, load);
        self.loader.cancel();
        self.scene_pending = false;
        self.wanted = None;
        self.requested = None;
        self.deadline = None;
        self.abandoned = false;
        self.dirty.clear();
        self.changed_asset = false;
        self.sync.invalidate();
        self.assets.recover(renderer)?;
        self.recovering = true;
        Ok(())
    }

    fn poll_recovery(
        &mut self,
        renderer: &mut Renderer,
        world: &mut World,
        load: AssetLoad,
    ) -> Result<bool, String> {
        match self.assets.poll_recovery(renderer, ASSET_UPLOAD_BYTES) {
            Ok(dome_asset::RecoveryProgress::Pending) => Ok(false),
            Ok(dome_asset::RecoveryProgress::Completed) => {
                self.assets.retire(renderer);
                if !self.assets.has_scene() {
                    assert!(
                        self.assets.request(Arc::clone(&self.scene), &[]),
                        "a recovered library loads its scene"
                    );
                    self.wanted = Some(Arc::clone(&self.scene));
                    self.requested = Some(Arc::clone(&self.scene));
                    self.deadline = Some(Instant::now() + load.timeout);
                    return Ok(true);
                }
                self.sync
                    .sync(&self.scene, world, &self.assets, &Changed::none());
                for (_, mut probe) in world.iter_mut::<dome_render::CaptureProbe>() {
                    probe.forget();
                }
                self.recovering = false;
                Ok(true)
            }
            Err(error) => {
                if renderer.device_lost() {
                    Ok(false)
                } else {
                    Err(error)
                }
            }
        }
    }

    fn update(
        &mut self,
        world: &mut World,
        registry: &Arc<Registry>,
        renderer: &mut Renderer,
        health: &GpuHealth<'_>,
        load: AssetLoad,
    ) -> Option<Reload> {
        if self.recovering && self.assets.recovering() {
            match self.poll_recovery(renderer, world, load) {
                Ok(true) => {
                    if !self.assets.loading() {
                        return Some(self.reloaded());
                    }
                }
                Ok(false) => return None,
                Err(error) => {
                    self.recovering = false;
                    self.messages.push(error);
                    world.insert_resource(Exit);
                    return Some(self.reloaded());
                }
            }
        }
        self.reconcile(world);
        if let Some(report) = self.watch.changed() {
            if let Some(errors) = report.errors
                && !errors.is_empty()
            {
                self.messages.push(errors.join("; "));
            }
            let change = report.change;
            self.renew = true;
            self.abandoned = false;
            self.change.absorb(change);
            self.changed_asset |= change.asset;
            let changed_paths = report.paths;
            self.dirty.extend(changed_paths.iter().cloned());
            if change.scene || change.prefab || change.model {
                let held = Arc::clone(registry);
                let schema: Arc<dyn dome_scene::Schema> = held;
                self.loader.request_with_changes(
                    &self.path,
                    self.root.clone(),
                    schema,
                    &changed_paths,
                );
                self.scene_pending = true;
            }
        }
        if self.scene_pending {
            let parsed = if load.blocking {
                match self.loader.wait(load.timeout) {
                    Some(result) => Some(result),
                    None => {
                        self.loader.cancel();
                        self.scene_pending = false;
                        self.messages.push(format!(
                            "the scene {} parses its reload within {:?}",
                            self.path.display(),
                            load.timeout,
                        ));
                        return Some(self.reloaded());
                    }
                }
            } else {
                self.loader.poll()
            };
            if let Some(result) = parsed {
                self.scene_pending = false;
                match result {
                    Ok(scene) => self.wanted = Some(Arc::new(scene)),
                    Err(error) => {
                        self.messages.push(format!("reload: {error}"));
                        return Some(self.reloaded());
                    }
                }
            }
        }
        if !self.abandoned
            && !self.assets.loading()
            && (self.changed_asset || self.wanted.is_some())
        {
            let wanted = self
                .wanted
                .clone()
                .unwrap_or_else(|| Arc::clone(&self.scene));
            if self.assets.request(Arc::clone(&wanted), &self.dirty) {
                self.dirty.clear();
                self.changed_asset = false;
                self.requested = Some(wanted);
                self.deadline = Some(Instant::now() + load.timeout);
                self.abandoned = false;
            }
        }
        let refresh = if load.blocking {
            if !self.assets.loading() {
                if self.change.any() && !self.changed_asset && self.wanted.is_none() {
                    return Some(self.reloaded());
                }
                return None;
            }
            match self.assets.wait(
                renderer,
                ASSET_UPLOAD_BYTES,
                Instant::now() + load.timeout,
                || health.unhealthy(),
            ) {
                WaitOutcome::Ready(refresh) => {
                    self.deadline = None;
                    refresh
                }
                WaitOutcome::Timeout => {
                    self.abandon(
                        renderer,
                        format!(
                            "the scene {} reloads its assets within {:?}",
                            self.path.display(),
                            load.timeout,
                        ),
                    );
                    return Some(self.reloaded());
                }
                WaitOutcome::Cancelled => {
                    self.abandon(
                        renderer,
                        format!(
                            "the scene {} stops loading its assets while its device fails",
                            self.path.display(),
                        ),
                    );
                    return Some(self.reloaded());
                }
            }
        } else {
            match self.assets.poll(renderer, ASSET_UPLOAD_BYTES) {
                Some(refresh) => {
                    self.deadline = None;
                    refresh
                }
                None => {
                    if self
                        .deadline
                        .is_some_and(|deadline| deadline <= Instant::now())
                    {
                        self.abandon(
                            renderer,
                            format!(
                                "the scene {} loads its assets within {:?}",
                                self.path.display(),
                                load.timeout,
                            ),
                        );
                        return Some(self.reloaded());
                    }
                    if self.change.any() && !self.changed_asset && self.wanted.is_none() {
                        return Some(self.reloaded());
                    }
                    return None;
                }
            }
        };
        let failed = self.requested.take();
        let requested = failed.expect("a polled refresh completes the request the scene made");
        if !refresh.errors.is_empty() {
            self.messages.push(refresh.message());
        }
        let recovered = std::mem::take(&mut self.recovering);
        let changed = recovered
            || self.sync.applied().is_none()
            || self.scene.diff(&requested).any()
            || refresh.changed.any();
        if changed {
            self.sync
                .sync(&requested, world, &self.assets, &refresh.changed);
            self.scene = Arc::clone(&requested);
            if recovered {
                for (_, mut probe) in world.iter_mut::<dome_render::CaptureProbe>() {
                    probe.forget();
                }
            }
        }
        if self.wanted.as_ref().map(|scene| scene.revision()) == Some(requested.revision()) {
            self.wanted = None;
        }
        self.assets.retire(renderer);
        Some(self.reloaded())
    }

    fn abandon(&mut self, renderer: &mut Renderer, message: String) {
        self.assets.cancel(renderer);
        self.deadline = None;
        self.abandoned = true;
        self.requested = None;
        self.messages.push(message);
    }

    fn reconcile(&mut self, world: &mut World) {
        if self.recovering || self.assets.loading() || self.sync.applied().is_none() {
            return;
        }
        self.sync
            .sync(&self.scene, world, &self.assets, &Changed::none());
    }

    fn stream(&mut self, renderer: &mut Renderer, budget: u64) {
        if self.assets.loading() || self.recovering {
            return;
        }
        if let Some(refresh) = self
            .assets
            .stream(Arc::clone(&self.scene), renderer, budget)
            && !refresh.errors.is_empty()
        {
            self.messages.push(refresh.message());
        }
    }

    fn take_error(&mut self) -> Option<String> {
        joined(&std::mem::take(&mut self.messages))
    }

    fn reloaded(&mut self) -> Reload {
        Reload {
            renew: std::mem::take(&mut self.renew),
            error: self.take_error(),
        }
    }

    fn take_change(&mut self) -> Option<Change> {
        let change = std::mem::take(&mut self.change);
        change.any().then_some(change)
    }

    fn rewatch(&mut self) {
        self.watch.renew(&self.scene);
    }
}

fn joined(messages: &[String]) -> Option<String> {
    (!messages.is_empty()).then(|| messages.join("; "))
}

fn phase_of(world: &World) -> f32 {
    world.resource::<Time>().map_or(1.0, |time| time.alpha())
}

fn render_views<'a>(
    planned: &[PlannedView],
    surface: Option<Box<SurfaceFrame>>,
    texture: &'a Texture,
) -> Vec<dome_render::RenderView<'a>> {
    let mut surface = surface;
    planned
        .iter()
        .map(|held| {
            let target = match surface.take() {
                Some(frame) => Target::Surface(frame),
                None => Target::Texture(texture),
            };
            let mut view = dome_render::RenderView::new(target).rect(held.rect);
            if let Some(camera) = held.camera {
                view = view.camera(camera);
            }
            if held.offset != Vec3::ZERO {
                view = view.offset(held.offset);
            }
            view
        })
        .collect()
}

fn device_error(error: GpuUnavailable) -> String {
    format!("the engine opens its render device: {error}")
}

impl Session {
    fn window(
        window: &Window,
        request: &GpuRequest,
        profiling: bool,
        shadow_grace: Option<u8>,
        cascade_grace: Option<u8>,
        point_grace: Option<u8>,
    ) -> Result<Self, String> {
        let context = Gpu::open_window(request, window.target()).map_err(device_error)?;
        let (width, height) = window.size();
        let surface = context.surface(width, height);
        let format = surface.format();
        let events = context.events();
        let mut renderer = Renderer::new(&context, format).map_err(device_error)?;
        renderer.profile(profiling);
        if let Some(frames) = shadow_grace {
            renderer.set_shadow_grace_frames(frames);
        }
        if let Some(frames) = cascade_grace {
            renderer.set_cascade_grace_frames(frames);
        }
        if let Some(frames) = point_grace {
            renderer.set_point_grace_frames(frames);
        }
        let shot_readback = Readbacks::new(context.device());
        Ok(Self {
            context,
            events,
            presentation: Presentation::Window(Box::new(surface)),
            renderer,
            shot: None,
            shot_readback,
            width,
            height,
            format,
        })
    }

    fn headless(
        width: u32,
        height: u32,
        request: &GpuRequest,
        profiling: bool,
        shadow_grace: Option<u8>,
        cascade_grace: Option<u8>,
        point_grace: Option<u8>,
    ) -> Result<Self, String> {
        if width == 0 || height == 0 {
            return Err(format!(
                "a headless frame of {width} by {height} spans no target"
            ));
        }
        let context = Gpu::open(request).map_err(device_error)?;
        let format = TextureFormat::Rgba8Unorm;
        let target = Texture::new(
            context.device(),
            "dome headless target",
            width,
            height,
            1,
            format,
            TextureUsages::RENDER_ATTACHMENT | TextureUsages::COPY_SRC,
        );
        let events = context.events();
        let mut renderer = Renderer::new(&context, format).map_err(device_error)?;
        renderer.profile(profiling);
        if let Some(frames) = shadow_grace {
            renderer.set_shadow_grace_frames(frames);
        }
        if let Some(frames) = cascade_grace {
            renderer.set_cascade_grace_frames(frames);
        }
        if let Some(frames) = point_grace {
            renderer.set_point_grace_frames(frames);
        }
        let shot_readback = Readbacks::new(context.device());
        Ok(Self {
            context,
            events,
            presentation: Presentation::Offscreen(Box::new(target)),
            renderer,
            shot: None,
            shot_readback,
            width,
            height,
            format,
        })
    }

    fn resurface(&mut self, window: &Window) -> bool {
        let (width, height) = window.size();
        let surface = self.context.surface(width, height);
        let adopted = surface.format() == self.format;
        self.presentation = Presentation::Window(Box::new(surface));
        adopted
    }

    fn draw_window(
        &mut self,
        world: &mut World,
        clear: [f32; 4],
        width: u32,
        height: u32,
        planned: &[PlannedView],
    ) -> Result<bool, GpuFailure> {
        let frame = {
            let Presentation::Window(surface) = &mut self.presentation else {
                panic!("a windowed application presents its surface");
            };
            if surface.width() != width || surface.height() != height {
                surface.resize(width, height);
            }
            surface.acquire()?
        };
        let Some(frame) = frame else {
            return Ok(false);
        };
        self.width = frame.width();
        self.height = frame.height();
        if frame.format() != self.format {
            frame.discard();
            return Err(GpuFailure::SurfaceFormat);
        }
        let texture = frame.texture().clone();
        self.renderer.set_interpolation(phase_of(world));
        self.renderer
            .render_views(
                world,
                render_views(planned, Some(Box::new(frame)), &texture),
                clear,
                None,
            )
            .map_err(GpuFailure::from)?;
        Ok(true)
    }

    fn draw_headless(
        &mut self,
        world: &mut World,
        clear: [f32; 4],
        screenshot: bool,
        planned: &[PlannedView],
    ) -> Result<Option<Vec<u8>>, String> {
        if self.pending_shot() {
            let Some(bytes) = self
                .shot_readback
                .take()
                .map_err(|failure| failure.to_string())?
            else {
                return Ok(None);
            };
            let shot = self
                .shot
                .as_ref()
                .expect("a captured frame holds its target");
            let rgba = shot.rgba(&bytes);
            return Ok(Some(dome_image::encode(self.width, self.height, &rgba)));
        }
        if screenshot {
            let width = self.width;
            let height = self.height;
            self.ensure_shot(width, height);
            let shot = self
                .shot
                .as_ref()
                .expect("a captured frame holds its target");
            self.renderer.set_interpolation(phase_of(world));
            self.renderer
                .render_views(world, render_views(planned, None, shot), clear, None)
                .map_err(|failure| failure.to_string())?;
            let shot = self
                .shot
                .as_ref()
                .expect("a captured frame holds its target");
            let device = self.context.device().clone();
            let mut readback = self
                .shot_readback
                .acquire("dome screenshot readback", shot.readback_bytes());
            let mut submission = Submission::new(&device, "dome screenshot");
            readback.copy_texture(&mut submission, shot);
            let committed = submission
                .submit(&self.context.queue())
                .map_err(|failure| format!("{failure}"))?;
            self.shot_readback.submit(readback);
            self.shot_readback.committed(&committed);
            return Ok(None);
        }
        if let Presentation::Offscreen(texture) = &self.presentation {
            self.renderer.set_interpolation(phase_of(world));
            self.renderer
                .render_views(
                    world,
                    render_views(planned, None, texture.as_ref()),
                    clear,
                    None,
                )
                .map_err(|failure| failure.to_string())?;
        }
        Ok(None)
    }

    fn pending_shot(&self) -> bool {
        self.shot_readback.pending() > 0
    }

    fn ensure_shot(&mut self, width: u32, height: u32) {
        let recreate = self
            .shot
            .as_ref()
            .is_none_or(|texture| texture.width() != width || texture.height() != height);
        if !recreate {
            return;
        }
        self.shot = Some(Texture::new(
            self.context.device(),
            "dome screenshot",
            width,
            height,
            1,
            self.format,
            TextureUsages::RENDER_ATTACHMENT | TextureUsages::COPY_SRC,
        ));
    }
}

impl App {
    pub fn new() -> Self {
        Self::with_config(AppConfig::default())
            .expect("the default application config holds no journal to load")
    }

    fn fresh_world(step: Step, steps: NonZeroU32) -> World {
        let mut world = World::new();
        world.insert_resource(Time::new(step, steps));
        world.insert_resource(Input::default());
        world.insert_resource(FrameEdges::default());
        world.insert_resource(ClearColor::default());
        world.insert_resource(dome_physics::Gravity::default());
        world.insert_resource(GameEvents::default());
        world
    }

    pub fn with_config(mut config: AppConfig) -> Result<Self, String> {
        if config.record.is_some() && config.replay.is_some() {
            return Err(String::from(
                "an application records a journal or replays one, not both",
            ));
        }
        if config.writes.is_some() && (config.record.is_some() || config.replay.is_some()) {
            return Err(String::from(
                "an application writes its runtime properties outside a journal",
            ));
        }
        let writes = config
            .writes
            .as_ref()
            .map(|path| WriteScript::load(path))
            .transpose()?;
        config.gpu.timestamps |= config.stats;
        let fixed_step = Step::from_hz(config.fixed_hz);
        let mut world = Self::fresh_world(fixed_step, config.max_fixed_steps);
        dome_physics::prepare(&mut world);
        let mut fixed = Schedule::new();
        fixed.add_parallel(dome_animation::access(), move |world| {
            dome_animation::advance_view(world, fixed_step);
        });
        fixed.add_parallel(dome_ecs::propagation_access(), |world| {
            world.propagate_step();
        });
        fixed.add_parallel(dome_physics::access(), move |world| {
            dome_physics::step_view(world, fixed_step);
        });
        fixed.add_parallel(dome_ecs::propagation_access(), |world| {
            world.propagate_step();
        });
        fixed.add(|world: &mut World| {
            let collisions = world
                .resource_mut::<dome_physics::Collisions>()
                .map(dome_physics::Collisions::take_events)
                .unwrap_or_default();
            if collisions.is_empty() {
                return;
            }
            let events = world
                .resource_mut::<GameEvents>()
                .expect("an application keeps its game events");
            for collision in collisions {
                events.push(GameEvent::Collision(collision));
            }
        });
        let journal = Journal::new(fixed_step.duration());
        let replay = match config.replay.as_ref() {
            Some(path) => {
                let held = Journal::load(path)?;
                if held.fixed_nanos() != journal.fixed_nanos() {
                    return Err(format!(
                        "the journal {} replays at {} nanoseconds where this application steps {}",
                        path.display(),
                        held.fixed_nanos(),
                        journal.fixed_nanos(),
                    ));
                }
                if held.steps().is_empty() {
                    return Err(format!("the journal {} records no step", path.display()));
                }
                Some(held)
            }
            None => None,
        };
        Ok(Self {
            world,
            fixed,
            update: Schedule::new(),
            startup: Vec::new(),
            reloads: Vec::new(),
            observe_sections: Vec::new(),
            pick_observers: Vec::new(),
            pick_event_observers: Vec::new(),
            pointers: PointerPicks::default(),
            pick_inflight: std::collections::HashMap::new(),
            pick_tag: 0,
            config,
            journal,
            replay,
            writes,
            replayed: 0,
            fixed_step,
            wake: None,
            session: None,
            live: None,
            reload: None,
            started: false,
            headless: false,
            startup_pending: false,
            occluded: false,
            loading_camera: None,
        })
    }

    pub fn world(&self) -> &World {
        &self.world
    }

    pub fn world_mut(&mut self) -> &mut World {
        &mut self.world
    }

    pub fn observe(&self) -> dome_toml::Toml {
        let frames = self.world.resource::<Time>().map_or(0, Time::frame);
        let document = dome_schema::observe_document(
            &self.world,
            &self.config.registry,
            frames,
            state_digest(&self.world),
        );
        let mut fields = document
            .object_fields("the observation")
            .expect("an observation document holds an object");
        for (name, observe) in &self.observe_sections {
            fields.push((String::from(*name), observe(&self.world)));
        }
        dome_toml::Toml::object(fields)
    }

    pub fn registry(&self) -> Arc<Registry> {
        Arc::clone(&self.config.registry)
    }

    pub fn replayed(&self) -> usize {
        self.replayed
    }

    pub fn reload_error(&self) -> Option<&str> {
        self.reload.as_deref()
    }

    pub fn add_fixed(&mut self, system: impl System) -> &mut Self {
        self.fixed.add(system);
        self
    }

    pub fn add_system(&mut self, system: impl System) -> &mut Self {
        self.update.add(system);
        self
    }

    pub fn add_fixed_parallel(
        &mut self,
        access: Access,
        run: impl FnMut(&mut WorldView) + Send + 'static,
    ) -> &mut Self {
        self.fixed.add_parallel(access, run);
        self
    }

    pub fn add_parallel(
        &mut self,
        access: Access,
        run: impl FnMut(&mut WorldView) + Send + 'static,
    ) -> &mut Self {
        self.update.add_parallel(access, run);
        self
    }

    pub fn add_startup(
        &mut self,
        setup: impl Fn(&mut World, &mut Renderer) + 'static,
    ) -> &mut Self {
        self.startup.push(Box::new(setup));
        self
    }

    pub fn add_reload(&mut self, reload: impl Fn(&mut World, Change) + 'static) -> &mut Self {
        self.reloads.push(Box::new(reload));
        self
    }

    pub fn add_observe(
        &mut self,
        name: &'static str,
        observe: impl Fn(&World) -> dome_toml::Toml + 'static,
    ) -> &mut Self {
        assert!(
            !self.observe_sections.iter().any(|(held, _)| *held == name),
            "the application observes the section {name} twice",
        );
        self.observe_sections.push((name, Box::new(observe)));
        self
    }

    pub fn add_pick(&mut self, observer: impl Fn(&mut World, Pick) + 'static) -> &mut Self {
        self.pick_observers.push(Box::new(observer));
        self
    }

    pub fn add_pick_event(
        &mut self,
        observer: impl Fn(&mut World, PickEvent) + 'static,
    ) -> &mut Self {
        self.pick_event_observers.push(Box::new(observer));
        self
    }

    pub fn run(self) -> Result<(), String> {
        if self.config.record.is_some() || self.config.replay.is_some() {
            return Err(String::from(
                "an application records and replays its journal headlessly",
            ));
        }
        let config = self.config.window.clone();
        let app = run_window(config, self)?;
        match app.reload {
            Some(error) => Err(error),
            None => Ok(()),
        }
    }

    pub fn run_headless(&mut self, config: HeadlessConfig) -> Result<Option<Vec<u8>>, String> {
        self.headless = true;
        self.config.audio = false;
        if !config.frames.is_none_or(|frames| frames > 0) {
            return Err(String::from("a headless run walks at least one frame"));
        }
        if config.asset_timeout <= Duration::ZERO {
            return Err(String::from("a headless run waits for its assets"));
        }
        if let Some(writes) = &self.writes
            && let Some(frames) = config.frames
            && let Some(frame) = writes.last_frame()
            && frame >= frames
        {
            return Err(format!(
                "a headless run of {frames} frames never reaches its write at frame {frame}",
            ));
        }
        let mut session = Session::headless(
            config.width,
            config.height,
            &self.config.gpu,
            self.config.stats,
            self.config.shadow_grace,
            self.config.cascade_grace,
            self.config.point_grace,
        )?;
        self.start(&mut session, true, config.asset_timeout);
        let step = self
            .world
            .resource::<Time>()
            .expect("an application keeps its time")
            .step();
        let frame_span = config.frame_delta.unwrap_or_else(|| Elapsed::from(step));
        let started = Instant::now();
        let mut frame = 0u64;
        let replayed = self
            .replay
            .as_ref()
            .map(|journal| journal.steps().len() as u64);
        let mut screenshot = None;
        loop {
            match session.events.condition() {
                GpuCondition::Healthy => {}
                GpuCondition::Lost => {
                    session = self.restart_headless(&config, session)?;
                    continue;
                }
                GpuCondition::Fault(message) => {
                    return Err(format!("the graphics device fails: {message}"));
                }
            }
            self.reload_scene(&mut session, config.asset_timeout);
            let loading = self.loading();
            if self.recovering() {
                self.input_mut().resume();
                continue;
            }
            if loading || session.pending_shot() {
                self.input_mut().resume();
            } else {
                if let Some(writes) = self.writes.as_mut() {
                    writes.apply(&mut self.world, &self.config.registry, frame)?;
                }
                self.step(frame_span)?;
            }
            let exit = self.world.remove_resource::<Exit>().is_some();
            let clear = self
                .world
                .resource::<ClearColor>()
                .expect("an application keeps its clear color")
                .0;
            self.sync_debug();
            frame += 1;
            let last = exit
                || replayed.is_some_and(|steps| self.replayed as u64 >= steps)
                || config.frames.is_some_and(|frames| frame >= frames);
            let planned = plan_views(
                self.view_layout(),
                &self.world,
                config.width,
                config.height,
                self.views_ready(),
            )?;
            if let Some(png) = session.draw_headless(
                &mut self.world,
                clear,
                config.screenshot && last,
                &planned,
            )? {
                screenshot = Some(png);
            }
            let captures = session
                .renderer
                .take_captures(&self.world)
                .map_err(|failure| failure.to_string())?;
            dome_render::install_captures(&mut self.world, captures);
            self.print_stats(&mut session)
                .map_err(|failure| failure.to_string())?;
            if last && !(config.screenshot && session.pending_shot()) {
                session
                    .renderer
                    .wait()
                    .map_err(|failure| failure.to_string())?;
                while self
                    .print_stats(&mut session)
                    .map_err(|failure| failure.to_string())?
                {}
                match session.events.condition() {
                    GpuCondition::Healthy => break,
                    GpuCondition::Lost => {
                        session = self.restart_headless(&config, session)?;
                        continue;
                    }
                    GpuCondition::Fault(message) => {
                        return Err(format!("the graphics device fails: {message}"));
                    }
                }
            }
            if config.realtime {
                let next = started + frame_span.duration().mul_f64(frame as f64);
                let now = Instant::now();
                if next > now {
                    std::thread::sleep(next - now);
                }
            }
        }
        if let Some(writes) = &self.writes
            && let Some(frame) = writes.pending_frame()
        {
            return Err(format!(
                "a headless run ends before its write at frame {frame}",
            ));
        }
        if let Some(path) = self.config.record.clone() {
            self.journal.write(&path)?;
        }
        if let Some(error) = self.reload.take() {
            return Err(error);
        }
        Ok(screenshot)
    }

    fn restart_headless(
        &mut self,
        config: &HeadlessConfig,
        previous: Session,
    ) -> Result<Session, String> {
        self.reopen(
            Session::headless(
                config.width,
                config.height,
                &self.config.gpu,
                self.config.stats,
                self.config.shadow_grace,
                self.config.cascade_grace,
                self.config.point_grace,
            )?,
            Some(previous),
            AssetLoad {
                blocking: true,
                timeout: config.asset_timeout,
            },
        )
    }

    fn start(&mut self, session: &mut Session, focused: bool, asset_timeout: Duration) {
        let load = AssetLoad {
            blocking: self.headless,
            timeout: asset_timeout,
        };
        if self.config.audio {
            self.world.insert_resource(Audio::open());
        }
        self.input_mut().handle(Event::Focused(focused));
        let mut loaded = false;
        if let Some(file) = self.config.scene.clone() {
            match self.load_scene(session, file, load) {
                Ok(()) => {
                    loaded = true;
                    self.reload = self.live.as_mut().and_then(LiveScene::take_error);
                }
                Err(error) => {
                    eprintln!("{error}");
                    self.reload = Some(error);
                    self.world.insert_resource(Exit);
                }
            }
        }
        if !load.blocking && loaded {
            let camera = self.world.spawn();
            self.world.insert(
                camera,
                Transform::from_translation(Vec3::new(0.0, 1.0, 4.0)),
            );
            self.world
                .insert(camera, Camera::new(std::f32::consts::FRAC_PI_2, 0.1, 100.0));
            self.loading_camera = Some(camera);
        }
        if loaded && !self.scene_ready() {
            self.startup_pending = !self.startup.is_empty();
        } else {
            self.settle_startup(session);
        }
        self.started = true;
    }

    fn wake(&self) -> impl Fn() + Send + Sync + 'static {
        let waker = self.wake.clone();
        move || {
            if let Some(waker) = &waker {
                waker.wake();
            }
        }
    }

    fn load_scene(
        &mut self,
        session: &mut Session,
        file: SceneConfig,
        load: AssetLoad,
    ) -> Result<(), String> {
        let wake = self.wake();
        let health = GpuHealth {
            context: &session.context,
            events: &session.events,
        };
        let live = LiveScene::new(
            file,
            &self.config.registry,
            &mut session.renderer,
            &health,
            &mut self.world,
            load,
            wake,
        )?;
        self.live = Some(live);
        Ok(())
    }

    fn recover(
        &mut self,
        session: &mut Session,
        mut live: LiveScene,
        load: AssetLoad,
    ) -> Result<(), String> {
        live.recover(&mut session.renderer, &mut self.world, load)?;
        self.live = Some(live);
        Ok(())
    }

    fn reopen(
        &mut self,
        mut session: Session,
        previous: Option<Session>,
        load: AssetLoad,
    ) -> Result<Session, String> {
        drop(previous);
        if let Some(live) = self.live.take() {
            self.recover(&mut session, live, load)?;
        }
        Ok(session)
    }

    fn scene_ready(&self) -> bool {
        self.live
            .as_ref()
            .is_some_and(|live| live.sync.applied().is_some())
    }

    fn loading(&self) -> bool {
        self.live
            .as_ref()
            .is_some_and(|live| live.sync.applied().is_none() && !live.abandoned)
    }

    fn recovering(&self) -> bool {
        self.live.as_ref().is_some_and(|live| live.recovering)
    }

    fn views_ready(&self) -> bool {
        !self.loading() && !self.recovering()
    }

    fn view_layout(&self) -> ViewLayout {
        if let Some(held) = self.config.views {
            return held;
        }
        self.live
            .as_ref()
            .and_then(|live| live.sync.applied())
            .map_or(ViewLayout::Single, |scene| scene.views())
    }

    fn sync_debug(&mut self) {
        if !self.config.debug {
            let _ = self.world.remove_resource::<Lines>();
            return;
        }
        let mut lines = Lines::new();
        for line in dome_physics::debug_lines(&self.world) {
            lines.push(line.start, line.end, line.color);
        }
        self.world.insert_resource(lines);
    }

    fn print_stats(&mut self, session: &mut Session) -> Result<bool, GpuFailure> {
        if !self.config.stats {
            return Ok(false);
        }
        let Some(stats) = session.renderer.take_stats().map_err(GpuFailure::from)? else {
            return Ok(false);
        };
        let starved = self
            .world
            .resource::<Audio>()
            .map_or(0, dome_audio::Audio::underruns);
        let resident_mb = self
            .live
            .as_ref()
            .map_or(0.0, |held| held.assets.residency().bytes as f64 / 1e6);
        println!("{}", stats_line(&stats, starved, resident_mb));
        Ok(true)
    }

    fn step(&mut self, span: Elapsed) -> Result<(), String> {
        let replaying = self.replay.is_some();
        let recording = self.config.record.is_some();
        let span = if replaying || recording {
            Elapsed::from(self.fixed_step)
        } else {
            span
        };
        let steps = self
            .world
            .resource_mut::<Time>()
            .expect("an application keeps its time")
            .advance(span);
        if (replaying || recording) && steps != 1 {
            return Err(String::from(
                "a journaled application steps one fixed step per frame",
            ));
        }
        let mut restore = None;
        let recorded = if replaying {
            self.replay_frame()?;
            None
        } else {
            let edges = if steps > 0 {
                self.input_mut().take_edges()
            } else {
                FrameEdges::default()
            };
            let recorded = recording.then(|| (self.input().state(), edges.clone()));
            if steps > 1 {
                self.world.insert_resource(edges.clone());
                restore = Some(edges);
            } else {
                self.world.insert_resource(edges);
            }
            recorded
        };
        for at in 0..steps {
            if at == 1 {
                self.world.insert_resource(FrameEdges::default());
            }
            if at + 1 == steps {
                capture(&mut self.world);
            }
            self.fixed.run(&mut self.world);
            self.world
                .resource_mut::<Time>()
                .expect("an application keeps its time")
                .consume();
            if let Some((input, edges)) = &recorded {
                self.journal.push(JournalStep {
                    input: input.clone(),
                    edges: edges.clone(),
                    digest: state_digest(&self.world),
                });
            }
            if replaying {
                self.verify_step(state_digest(&self.world))?;
            }
        }
        if let Some(edges) = restore {
            self.world.insert_resource(edges);
        }
        self.update.run(&mut self.world);
        self.world
            .resource_mut::<GameEvents>()
            .expect("an application keeps its game events")
            .clear();
        propagate_step(&mut self.world);
        let phase = phase_of(&self.world);
        self.world.with_view(dome_audio::access(), |view| {
            dome_audio::sync_view(view, phase);
        });
        let ended = self
            .world
            .resource_mut::<Audio>()
            .map(Audio::take_ended)
            .unwrap_or_default();
        let events = self
            .world
            .resource_mut::<GameEvents>()
            .expect("an application keeps its game events");
        for entity in ended {
            events.push(GameEvent::AudioEnded(entity));
        }
        if let Some(reason) = self
            .world
            .resource_mut::<Audio>()
            .and_then(Audio::take_stream_failure)
        {
            eprintln!("{reason}");
        }
        self.world
            .resource_mut::<Time>()
            .expect("an application keeps its time")
            .settle();
        Ok(())
    }

    fn input(&self) -> &Input {
        self.world
            .resource::<Input>()
            .expect("an application keeps its input")
    }

    fn input_mut(&mut self) -> &mut Input {
        self.world
            .resource_mut::<Input>()
            .expect("an application keeps its input")
    }

    fn replay_frame(&mut self) -> Result<(), String> {
        let (state, edges) = {
            let journal = self.replay.as_ref().expect("a replay holds its journal");
            let steps = journal.steps();
            let step = steps.get(self.replayed).ok_or_else(|| {
                format!(
                    "a replay runs past the {} steps its journal records",
                    steps.len(),
                )
            })?;
            (step.input.clone(), step.edges.clone())
        };
        self.world.insert_resource(Input::from_state(state));
        self.world.insert_resource(edges);
        Ok(())
    }

    fn verify_step(&mut self, digest: u64) -> Result<(), String> {
        let Some(journal) = &self.replay else {
            return Ok(());
        };
        let steps = journal.steps();
        let expected = steps[self.replayed].digest;
        if digest != expected {
            return Err(format!(
                "the step {} of a replay holds the state {digest:016x} where its journal records {expected:016x}",
                self.replayed,
            ));
        }
        self.replayed += 1;
        if self.replayed == steps.len() {
            self.world.insert_resource(Exit);
        }
        Ok(())
    }

    fn set_audio_paused(&mut self, paused: bool) {
        if let Some(audio) = self.world.resource_mut::<Audio>() {
            audio.set_paused(paused);
        }
    }

    fn settle_startup(&mut self, session: &mut Session) {
        for setup in &self.startup {
            setup(&mut self.world, &mut session.renderer);
        }
        propagate(&mut self.world);
    }

    fn reload_scene(&mut self, session: &mut Session, asset_timeout: Duration) {
        let load = AssetLoad {
            blocking: self.headless,
            timeout: asset_timeout,
        };
        if let Some(live) = &mut self.live {
            live.stream(&mut session.renderer, ASSET_UPLOAD_BYTES);
        }
        let reload = {
            let health = GpuHealth {
                context: &session.context,
                events: &session.events,
            };
            let Self {
                live,
                world,
                config,
                ..
            } = self;
            live.as_mut().and_then(|live| {
                live.update(
                    world,
                    &config.registry,
                    &mut session.renderer,
                    &health,
                    load,
                )
            })
        };
        let Some(reload) = reload else {
            if let Some(error) = self.live.as_mut().and_then(LiveScene::take_error) {
                eprintln!("{error}");
                self.reload = Some(error);
            }
            return;
        };
        if reload.renew
            && let Some(live) = &mut self.live
        {
            live.rewatch();
        }
        if self.scene_ready()
            && let Some(camera) = self.loading_camera.take()
        {
            self.world.despawn(camera);
        }
        if self.startup_pending && self.scene_ready() {
            self.startup_pending = false;
            self.settle_startup(session);
        }
        if self.scene_ready()
            && !self.startup_pending
            && let Some(change) = self.live.as_mut().and_then(LiveScene::take_change)
        {
            for observer in &self.reloads {
                observer(&mut self.world, change);
            }
        }
        if let Some(error) = &reload.error {
            eprintln!("{error}");
        }
        self.reload = reload.error;
    }
}

impl Handler for App {
    fn opened(&mut self, window: &Window, waker: Waker) -> Result<(), String> {
        self.wake = Some(waker);
        self.occluded = false;
        let session = Session::window(
            window,
            &self.config.gpu,
            self.config.stats,
            self.config.shadow_grace,
            self.config.cascade_grace,
            self.config.point_grace,
        )?;
        if self.started {
            self.session = Some(self.reopen(
                session,
                None,
                AssetLoad {
                    blocking: false,
                    timeout: ASSET_TIMEOUT,
                },
            )?);
            self.input_mut().handle(Event::Focused(window.has_focus()));
        } else {
            let mut session = session;
            self.start(&mut session, window.has_focus(), ASSET_TIMEOUT);
            self.session = Some(session);
        }
        self.input_mut().resume();
        Ok(())
    }

    fn frame(&mut self, window: &Window, span: Span) -> Flow {
        let Some(mut session) = self.session.take() else {
            return Flow::Continuous;
        };
        match session.events.condition() {
            GpuCondition::Healthy => {}
            GpuCondition::Lost => {
                return match self.recover_window(window, session) {
                    Ok(()) => Flow::Continuous,
                    Err(error) => self.fail(error),
                };
            }
            GpuCondition::Fault(message) => {
                return self.fail(format!("the graphics device fails: {message}"));
            }
        }
        match self.frame_session(&mut session, window, span) {
            Ok(flow) => {
                self.session = Some(session);
                flow
            }
            Err(GpuFailure::SurfaceOutdated | GpuFailure::SurfaceLost) => {
                if session.resurface(window) {
                    self.session = Some(session);
                    Flow::Continuous
                } else {
                    match self.recover_window(window, session) {
                        Ok(()) => Flow::Continuous,
                        Err(error) => self.fail(error),
                    }
                }
            }
            Err(GpuFailure::SurfaceFormat) => match self.recover_window(window, session) {
                Ok(()) => Flow::Continuous,
                Err(error) => self.fail(error),
            },
            Err(GpuFailure::DeviceLost(_)) => match self.recover_window(window, session) {
                Ok(()) => Flow::Continuous,
                Err(error) => self.fail(error),
            },
            Err(GpuFailure::Fault(message)) => {
                self.fail(format!("the graphics device fails: {message}"))
            }
        }
    }

    fn event(&mut self, _window: &Window, event: Event) {
        if let Event::Occluded(occluded) = &event {
            self.occluded = *occluded;
            self.input_mut().resume();
        }
        let (cursor, left_down) = {
            let input = self.input();
            (input.cursor(), input.button_down(MouseButton::Left))
        };
        self.pointers.observe(&event, cursor, left_down);
        if matches!(event, Event::Focused(false)) {
            self.pick_inflight.clear();
        }
        self.input_mut().handle(event);
    }

    fn suspended(&mut self, _window: &Window) {
        self.set_audio_paused(true);
        if let (Some(session), Some(live)) = (&self.session, &mut self.live) {
            live.unload(&session.renderer);
        }
        self.session = None;
        self.pointers.clear();
        self.pick_inflight.clear();
        self.input_mut().handle(Event::Focused(false));
    }

    fn closed(&mut self) {
        self.session = None;
    }
}

impl App {
    fn route_picks(
        &mut self,
        session: &mut Session,
        planned: &[PlannedView],
    ) -> Result<(), GpuFailure> {
        for pointer in self.pointers.take() {
            let Some(view) = route_pick(planned, pointer.position) else {
                continue;
            };
            let tag = self.pick_tag;
            self.pick_tag = self.pick_tag.wrapping_add(1);
            session
                .renderer
                .pick_tagged(
                    tag,
                    view,
                    Vec2::new(pointer.position[0], pointer.position[1]),
                )
                .map_err(GpuFailure::from)?;
            self.pick_inflight.insert(
                tag,
                PendingPick {
                    phase: pointer.phase,
                    source: pointer.source,
                    view,
                    position: pointer.position,
                },
            );
        }
        Ok(())
    }

    fn deliver_pick(&mut self, session: &mut Session) -> Result<(), GpuFailure> {
        while let Some((tag, pick)) = session
            .renderer
            .take_tagged_pick()
            .map_err(GpuFailure::from)?
        {
            let Some(pending) = self.pick_inflight.remove(&tag) else {
                continue;
            };
            let event = PickEvent {
                pick,
                phase: pending.phase,
                source: pending.source,
                view: pending.view,
                position: pending.position,
            };
            for observer in &self.pick_event_observers {
                observer(&mut self.world, event);
            }
            if pending.phase == PickPhase::Press {
                for observer in &self.pick_observers {
                    observer(&mut self.world, pick);
                }
            }
            self.world
                .resource_mut::<GameEvents>()
                .expect("an application keeps its game events")
                .push(GameEvent::Pick(event));
        }
        Ok(())
    }

    fn fail(&mut self, error: String) -> Flow {
        self.reload = Some(error);
        Flow::Exit
    }

    fn recover_window(&mut self, window: &Window, previous: Session) -> Result<(), String> {
        let session = Session::window(
            window,
            &self.config.gpu,
            self.config.stats,
            self.config.shadow_grace,
            self.config.cascade_grace,
            self.config.point_grace,
        )?;
        self.session = Some(self.reopen(
            session,
            Some(previous),
            AssetLoad {
                blocking: false,
                timeout: ASSET_TIMEOUT,
            },
        )?);
        Ok(())
    }

    fn frame_session(
        &mut self,
        session: &mut Session,
        window: &Window,
        span: Span,
    ) -> Result<Flow, GpuFailure> {
        self.reload_scene(session, ASSET_TIMEOUT);
        let (width, height) = window.size();
        if self.occluded || !window.spans_surface() {
            self.input_mut().resume();
            return Ok(Flow::Idle);
        }
        let loading = self.loading();
        self.set_audio_paused(loading);
        match span.elapsed() {
            None => {}
            Some(_) if loading => self.input_mut().resume(),
            Some(span) => {
                if let Err(error) = self.step(span) {
                    self.reload = Some(error);
                    return Ok(Flow::Exit);
                }
            }
        }
        let exit = self.world.remove_resource::<Exit>().is_some();
        let clear = self
            .world
            .resource::<ClearColor>()
            .expect("an application keeps its clear color")
            .0;
        self.sync_debug();
        if self.recovering() {
            return Ok(Flow::Wait(RECOVERY_POLL));
        }
        let planned = match plan_views(
            self.view_layout(),
            &self.world,
            width,
            height,
            self.views_ready(),
        ) {
            Ok(held) => held,
            Err(error) => {
                self.reload = Some(error);
                return Ok(Flow::Exit);
            }
        };
        let drawn = session.draw_window(&mut self.world, clear, width, height, &planned)?;
        if drawn {
            self.route_picks(session, &planned)?;
        }
        self.deliver_pick(session)?;
        let captures = session
            .renderer
            .take_captures(&self.world)
            .map_err(GpuFailure::from)?;
        dome_render::install_captures(&mut self.world, captures);
        self.print_stats(session)?;
        Ok(if exit {
            Flow::Exit
        } else if drawn {
            Flow::Continuous
        } else {
            Flow::Wait(SKIPPED_FRAME_POLL)
        })
    }
}

impl Default for App {
    fn default() -> Self {
        Self::new()
    }
}

impl dome_ecs::State for ClearColor {
    fn feed_state(&self, state: &mut dome_ecs::StateHasher) {
        for value in self.0 {
            state.feed_f32(value);
        }
    }
}

impl dome_ecs::State for Exit {
    fn feed_state(&self, _state: &mut dome_ecs::StateHasher) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_journal(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("dome-{name}-{}.toml", std::process::id()))
    }

    #[test]
    fn recording_and_replaying_is_rejected() {
        let error = App::with_config(AppConfig {
            record: Some(PathBuf::from("record.toml")),
            replay: Some(PathBuf::from("replay.toml")),
            ..Default::default()
        })
        .err()
        .expect("both journal modes are rejected");
        assert!(error.contains("not both"), "{error}");
    }

    #[test]
    fn writes_and_journals_are_rejected() {
        let error = App::with_config(AppConfig {
            record: Some(PathBuf::from("record.toml")),
            writes: Some(PathBuf::from("writes.toml")),
            ..Default::default()
        })
        .err()
        .expect("writes with a journal are rejected");
        assert!(error.contains("outside a journal"), "{error}");
        let missing = temp_journal("missing-writes");
        let _ = std::fs::remove_file(&missing);
        let error = App::with_config(AppConfig {
            writes: Some(missing),
            ..Default::default()
        })
        .err()
        .expect("a missing write manifest is rejected");
        assert!(!error.is_empty());
    }

    #[test]
    fn a_missing_replay_journal_is_an_error() {
        let missing = temp_journal("missing-replay");
        let _ = std::fs::remove_file(&missing);
        let error = App::with_config(AppConfig {
            replay: Some(missing),
            ..Default::default()
        })
        .err()
        .expect("a missing journal is rejected");
        assert!(!error.is_empty());
    }

    #[test]
    fn stats_line_keeps_one_bounded_calibration_segment() {
        let stats = FrameStats {
            frame: 1,
            width: 640,
            height: 360,
            spot_cone_tolerance: dome_animation::SPOT_CONE_TOLERANCE,
            reflection_generations: 2,
            cascade_grace: 1,
            point_grace: 1,
            ssao_step: 0.077_254_25,
            temporal_samples: 8,
            lod_counts: [1, 0, 0, 0],
            ..FrameStats::default()
        };
        let line = stats_line(&stats, 0, 0.0);
        assert_eq!(line.matches("calibration").count(), 1);
        assert!(line.len() <= 520, "stats line spans {} chars", line.len());
        let order = [
            "cone -/",
            "refl 2g -",
            "grace 1/1",
            "step 0.0773/8",
            "lod 1/0/0/0",
            "irr 0 texels",
            "assets 0.0MB resident",
            "memory geometry",
        ];
        let mut at = 0;
        for segment in order {
            let found = line[at..]
                .find(segment)
                .unwrap_or_else(|| panic!("segment {segment} in order"));
            at += found + segment.len();
        }
    }

    #[test]
    fn stats_line_appends_pass_timings_after_the_fixture() {
        let mut stats = FrameStats {
            frame: 1,
            width: 640,
            height: 360,
            spot_cone_tolerance: dome_animation::SPOT_CONE_TOLERANCE,
            reflection_generations: 2,
            cascade_grace: 1,
            point_grace: 1,
            ssao_step: 0.077_254_25,
            temporal_samples: 8,
            lod_counts: [1, 0, 0, 0],
            ..FrameStats::default()
        };
        let base = stats_line(&stats, 0, 0.0);
        assert_eq!(base.len(), 504, "the fixture line spans its baseline");
        stats.passes = vec![
            dome_gpu::PassTime {
                label: "shadow",
                seconds: 0.001,
            },
            dome_gpu::PassTime {
                label: "environment",
                seconds: 0.0123,
            },
        ];
        let line = stats_line(&stats, 0, 0.0);
        let suffix = " shadow 1.00ms environment 12.30ms";
        assert!(line.ends_with(suffix), "{line}");
        assert_eq!(line.len(), base.len() + suffix.len());
        assert_eq!(line.matches("calibration").count(), 1);
        assert!(line.len() <= 600, "stats line spans {} chars", line.len());
    }

    #[test]
    fn an_empty_replay_journal_is_an_error() {
        let path = temp_journal("empty-replay");
        Journal::new(Step::from_hz(60.0).duration())
            .write(&path)
            .expect("the empty journal writes");
        let result = App::with_config(AppConfig {
            replay: Some(path.clone()),
            ..Default::default()
        });
        let _ = std::fs::remove_file(&path);
        let error = result.err().expect("an empty journal is rejected");
        assert!(error.contains("records no step"), "{error}");
    }

    #[test]
    fn observing_writes_steps_and_nodes() {
        let mut app = App::new();
        let entity = app.world_mut().spawn();
        app.world_mut().insert(
            entity,
            dome_schema::SceneNode {
                id: String::from("cube"),
            },
        );
        app.world_mut().insert(
            entity,
            dome_ecs::LocalTransform(dome_math::Transform::from_translation(
                dome_math::Vec3::new(1.0, 2.0, 3.0),
            )),
        );
        let text = app.observe().write();
        let document = dome_toml::Toml::parse(&text, "the observation").expect("valid TOML");
        let fields = document.object_fields("the observation").unwrap();
        let held = |key: &str| {
            fields
                .iter()
                .find(|(name, _)| name == key)
                .unwrap_or_else(|| panic!("the observation holds {key}"))
                .1
                .clone()
        };
        assert_eq!(
            held("format").string_value("format").unwrap(),
            "dome_observe"
        );
        assert_eq!(held("frames").u64_value("frames").unwrap(), 0);
        assert_eq!(held("digest").string_value("digest").unwrap().len(), 16);
        assert!(
            held("materials")
                .array_items("materials")
                .unwrap()
                .is_empty()
        );
        let nodes = held("nodes").array_items("nodes").unwrap();
        assert_eq!(nodes.len(), 1);
        let node = nodes[0].clone().object_fields("the node").unwrap();
        let field = |key: &str| {
            node.iter()
                .find(|(name, _)| name == key)
                .unwrap_or_else(|| panic!("the node holds {key}"))
                .1
                .clone()
        };
        assert_eq!(field("id").string_value("id").unwrap(), "cube");
        let transform = field("transform").object_fields("transform").unwrap();
        let translation = transform
            .iter()
            .find(|(name, _)| name == "translation")
            .unwrap()
            .1
            .clone()
            .array_items("translation")
            .unwrap()
            .into_iter()
            .map(|item| item.f32_value("translation").unwrap())
            .collect::<Vec<_>>();
        assert_eq!(translation, vec![1.0, 2.0, 3.0]);
    }

    #[test]
    fn observation_appends_registered_sections() {
        let mut app = App::new();
        app.add_observe("probe", |_| {
            dome_toml::Toml::object([("value", dome_toml::Toml::whole(7))])
        });
        let text = app.observe().write();
        let document = dome_toml::Toml::parse(&text, "the observation").expect("valid TOML");
        let fields = document.object_fields("the observation").unwrap();
        let probe = fields
            .iter()
            .find(|(name, _)| name == "probe")
            .expect("the observation holds probe")
            .1
            .clone()
            .object_fields("probe")
            .expect("a probe object");
        assert_eq!(
            probe
                .iter()
                .find(|(name, _)| name == "value")
                .expect("probe value")
                .1
                .clone()
                .u64_value("value")
                .expect("a whole number"),
            7
        );
    }

    fn simulated_app() -> App {
        let mut app = App::new();
        let ground = app.world_mut().spawn();
        app.world_mut().insert(
            ground,
            dome_ecs::LocalTransform(dome_math::Transform::IDENTITY),
        );
        app.world_mut().insert(
            ground,
            dome_physics::RigidBody::new(dome_physics::BodyKind::Static),
        );
        app.world_mut().insert(
            ground,
            dome_physics::Collider::new(dome_physics::Shape::cuboid(dome_math::Vec3::new(
                10.0, 0.5, 10.0,
            ))),
        );
        let ball = app.world_mut().spawn();
        app.world_mut().insert(
            ball,
            dome_ecs::LocalTransform(dome_math::Transform::from_translation(
                dome_math::Vec3::new(0.0, 3.0, 0.0),
            )),
        );
        app.world_mut().insert(
            ball,
            dome_physics::RigidBody::new(dome_physics::BodyKind::Dynamic),
        );
        app.world_mut().insert(
            ball,
            dome_physics::Collider::new(dome_physics::Shape::sphere(0.5)),
        );
        app
    }

    #[test]
    fn fixed_physics_collisions_reach_the_game_event_queue_before_update() {
        let mut app = App::new();
        let ground = app.world_mut().spawn();
        app.world_mut().insert(
            ground,
            dome_ecs::LocalTransform(dome_math::Transform::IDENTITY),
        );
        app.world_mut().insert(
            ground,
            dome_physics::RigidBody::new(dome_physics::BodyKind::Static),
        );
        app.world_mut().insert(
            ground,
            dome_physics::Collider::new(dome_physics::Shape::cuboid(dome_math::Vec3::new(
                10.0, 0.5, 10.0,
            ))),
        );
        let ball = app.world_mut().spawn();
        app.world_mut().insert(
            ball,
            dome_ecs::LocalTransform(dome_math::Transform::from_translation(
                dome_math::Vec3::new(0.0, 1.2, 0.0),
            )),
        );
        app.world_mut().insert(
            ball,
            dome_physics::RigidBody::new(dome_physics::BodyKind::Dynamic),
        );
        app.world_mut().insert(
            ball,
            dome_physics::Collider::new(dome_physics::Shape::sphere(0.5)),
        );
        let seen = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let observed = std::rc::Rc::clone(&seen);
        app.add_system(move |world: &mut World| {
            observed.borrow_mut().extend(
                world
                    .resource::<GameEvents>()
                    .expect("an application keeps its game events")
                    .iter()
                    .cloned(),
            );
        });
        let elapsed = Elapsed::from(Step::from_hz(60.0));
        for _ in 0..120 {
            app.step(elapsed).expect("the step runs");
        }
        let seen = seen.borrow();
        let collision = seen
            .iter()
            .find_map(|event| match event {
                GameEvent::Collision(held) => Some(held),
                _ => None,
            })
            .expect("the falling ball reports its collision");
        assert_eq!(collision.phase, dome_physics::CollisionPhase::Begin);
        assert!(
            (collision.first == ball && collision.second == ground)
                || (collision.first == ground && collision.second == ball)
        );
        assert!(
            app.world()
                .resource::<GameEvents>()
                .expect("an application keeps its game events")
                .is_empty()
        );
    }

    #[test]
    fn parallel_schedule_matches_exclusive_engine_step_digest() {
        use crate::state_digest;
        use dome_animation::{
            AnimationGraph, AnimationMachine, Clip, ClipSource, Interpolation, Property, StateDesc,
            Track,
        };
        use dome_ecs::AuthoredTransform;
        use dome_math::Transform;
        use std::sync::Arc;

        fn pipeline_world() -> World {
            let mut world = App::fresh_world(
                Step::from_hz(60.0),
                NonZeroU32::new(8).expect("an application steps a fixed system"),
            );
            dome_physics::prepare(&mut world);
            let ground = world.spawn();
            world.insert(ground, dome_ecs::LocalTransform(Transform::IDENTITY));
            world.insert(
                ground,
                dome_physics::RigidBody::new(dome_physics::BodyKind::Static),
            );
            world.insert(
                ground,
                dome_physics::Collider::new(dome_physics::Shape::cuboid(dome_math::Vec3::new(
                    10.0, 0.5, 10.0,
                ))),
            );
            let ball = world.spawn();
            world.insert(
                ball,
                dome_ecs::LocalTransform(Transform::from_translation(dome_math::Vec3::new(
                    0.0, 3.0, 0.0,
                ))),
            );
            world.insert(
                ball,
                dome_physics::RigidBody::new(dome_physics::BodyKind::Dynamic),
            );
            world.insert(
                ball,
                dome_physics::Collider::new(dome_physics::Shape::sphere(0.5)),
            );
            let target = world.spawn();
            world.insert(
                target,
                AuthoredTransform(Transform::from_translation(dome_math::Vec3::new(
                    -1.0, 0.0, 0.0,
                ))),
            );
            world.insert(
                target,
                dome_ecs::LocalTransform(Transform::from_translation(dome_math::Vec3::new(
                    -1.0, 0.0, 0.0,
                ))),
            );
            let track = Track::new(
                "node",
                Property::Translation,
                Interpolation::Linear,
                vec![0.0, 1.0],
                vec![0.0, 0.0, 0.0, 2.0, 0.0, 0.0],
            )
            .expect("a translation track holds its samples");
            let source = Arc::new(ClipSource::new(
                "clip",
                Arc::new(Clip::new(vec![track])),
                Arc::from([target]),
            ));
            let graph = Arc::new(AnimationGraph::new(
                "graph",
                Vec::new(),
                vec![StateDesc {
                    id: String::from("idle"),
                    source,
                    speed: 1.0,
                    looped: true,
                }],
                Vec::new(),
                0,
            ));
            let player = world.spawn();
            world.insert(player, AnimationMachine::new(graph, true, 0.0));
            world
        }

        fn schedule(step: Step) -> Schedule {
            let mut held = Schedule::new();
            held.add_parallel(dome_animation::access(), move |view| {
                dome_animation::advance_view(view, step);
            });
            held.add_parallel(dome_ecs::propagation_access(), |view| {
                view.propagate_step();
            });
            held.add_parallel(dome_physics::access(), move |view| {
                dome_physics::step_view(view, step);
            });
            held.add_parallel(dome_ecs::propagation_access(), |view| {
                view.propagate_step();
            });
            held
        }

        let fixed = Step::from_hz(60.0);
        let mut shared = pipeline_world();
        let mut exclusive = pipeline_world();
        assert_eq!(state_digest(&shared), state_digest(&exclusive));
        let mut shared_schedule = schedule(fixed);
        for _ in 0..30 {
            shared_schedule.run(&mut shared);
            propagate_step(&mut shared);
            dome_animation::advance(&mut exclusive, fixed);
            dome_physics::step(&mut exclusive, fixed);
            propagate_step(&mut exclusive);
            assert_eq!(state_digest(&shared), state_digest(&exclusive));
        }
    }

    #[test]
    fn state_digest_tracks_simulated_physics_and_replays_deterministically() {
        let mut first = simulated_app();
        let mut second = simulated_app();
        let before = state_digest(first.world());
        assert_eq!(before, state_digest(second.world()));
        let elapsed = Elapsed::from(Step::from_hz(60.0));
        for _ in 0..30 {
            first.step(elapsed).expect("the first application steps");
            second.step(elapsed).expect("the second application steps");
        }
        let after = state_digest(first.world());
        assert_ne!(before, after);
        assert_eq!(after, state_digest(second.world()));
    }

    #[test]
    fn a_replay_at_another_step_is_an_error() {
        let path = temp_journal("wrong-step-replay");
        Journal::new(Duration::from_millis(33))
            .write(&path)
            .expect("the journal writes");
        let result = App::with_config(AppConfig {
            replay: Some(path.clone()),
            ..Default::default()
        });
        let _ = std::fs::remove_file(&path);
        let error = result.err().expect("a journal at another step is rejected");
        assert!(error.contains("replays at"), "{error}");
    }

    const VIEW_SCENE: &str = r#"format = "dome_scene"
models = []
images = []
sounds = []
environments = []
animations = []
graphs = []

[[meshes]]
id = "cube"
shape = "cube"

[[materials]]
id = "red"
base_color = [1.0, 0.0, 0.0]
alpha = 1.0
alpha_mode = "opaque"
alpha_cutoff = 0.5
metallic = 0.0
roughness = 0.6
normal_scale = 1.0
occlusion_strength = 1.0
emissive = [0.5, 0.0, 0.0]

[[nodes]]
id = "left"
transform = { translation = [0.0, 0.0, 4.0], rotation = [0.0, 0.0, 0.0, 1.0], scale = [1.0, 1.0, 1.0] }
camera = { vertical_fov = 60.0, near = 0.1, far = 100.0 }

[[nodes]]
id = "right"
transform = { translation = [0.0, 0.0, 4.0], rotation = [0.0, 1.0, 0.0, 0.0], scale = [1.0, 1.0, 1.0] }
camera = { vertical_fov = 60.0, near = 0.1, far = 100.0 }

[[nodes]]
id = "cube"
mesh = { mesh = "cube", material = "red", tint = [1.0, 1.0, 1.0] }
"#;

    fn pixel_bytes(rgba: &[u8], width: u32, x: u32, y: u32) -> [u8; 4] {
        let at = ((y * width + x) * 4) as usize;
        rgba[at..at + 4]
            .try_into()
            .expect("a pixel spans four bytes")
    }

    fn view_scene_root(name: &str, scene_views: Option<ViewLayout>) -> PathBuf {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let at = NEXT.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let root =
            std::env::temp_dir().join(format!("dome-app-{name}-{}-{at}", std::process::id(),));
        let scenes = root.join("scenes");
        std::fs::create_dir_all(&scenes).expect("the test scene folder opens");
        let block = match scene_views {
            None => String::new(),
            Some(ViewLayout::Stereo { separation }) => {
                format!("[views]\nlayout = \"stereo\"\nseparation = {separation}\n\n")
            }
            Some(held) => format!("[views]\nlayout = \"{}\"\n\n", held.name()),
        };
        let text = VIEW_SCENE.replace("[[meshes]]", &format!("{block}[[meshes]]"));
        std::fs::write(scenes.join("main.scene.toml"), text).expect("the test scene writes");
        root
    }

    fn screenshot_views(
        layout: Option<ViewLayout>,
        scene_views: Option<ViewLayout>,
        name: &str,
    ) -> Vec<u8> {
        let root = view_scene_root(name, scene_views);
        let path = root.join("scenes").join("main.scene.toml");
        let mut app = App::with_config(AppConfig {
            scene: Some(SceneConfig {
                path,
                root: root.clone(),
            }),
            views: layout,
            ..Default::default()
        })
        .expect("the screenshot application holds its config");
        let result = app.run_headless(HeadlessConfig {
            width: 64,
            height: 32,
            frames: Some(1),
            screenshot: true,
            ..Default::default()
        });
        let _ = std::fs::remove_dir_all(&root);
        result
            .expect("the headless scene captures its views")
            .expect("the headless screenshot encodes a frame")
    }

    const RECOVERY_SCENE: &str = r#"format = "dome_scene"
models = []
images = [{ id = "pixel", path = "assets/pixel.png", min_filter = "linear", mag_filter = "linear", mip_filter = "linear", wrap_u = "repeat", wrap_v = "repeat" }]
sounds = []
environments = [{ id = "sky", atmosphere = {} }]
animations = []
graphs = []

[[meshes]]
id = "cube"
shape = "cube"

[[materials]]
id = "grey"
base_color = [1.0, 1.0, 1.0]
alpha = 1.0
alpha_mode = "opaque"
alpha_cutoff = 0.5
metallic = 0.0
roughness = 0.6
normal_scale = 1.0
occlusion_strength = 1.0
emissive = [0.0, 0.0, 0.0]
base_color_image = "pixel"

[[nodes]]
id = "camera"
transform = { translation = [0.0, 1.0, 4.0], rotation = [0.0, 0.0, 0.0, 1.0], scale = [1.0, 1.0, 1.0] }
camera = { vertical_fov = 60.0, near = 0.1, far = 1000.0 }
"#;

    fn recovery_fixture(name: &str) -> Option<(PathBuf, Gpu, Library, Renderer)> {
        let gpu = match dome_gpu::Gpu::open(&GpuRequest::default()) {
            Ok(gpu) => gpu,
            Err(GpuUnavailable::NoAdapter(_) | GpuUnavailable::NoDevice(_)) => return None,
            Err(error) => panic!("{error}"),
        };
        let root =
            std::env::temp_dir().join(format!("dome-app-recovery-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("assets")).expect("the asset folder opens");
        std::fs::create_dir_all(root.join("scenes")).expect("the scene folder opens");
        std::fs::write(
            root.join("assets/pixel.png"),
            dome_image::encode(1, 1, &[255, 0, 0, 255]),
        )
        .expect("the test image writes");
        let scene_path = root.join("scenes/main.scene.toml");
        std::fs::write(&scene_path, RECOVERY_SCENE).expect("the test scene writes");
        let scene = Arc::new(
            Scene::load(&scene_path, &root, Arc::new(Registry::default()))
                .expect("the recovery scene parses"),
        );
        let mut renderer = Renderer::new(&gpu, TextureFormat::Rgba8Unorm)
            .unwrap_or_else(|failure| panic!("{failure}"));
        let library =
            dome_asset::Library::build(&scene, &mut renderer).expect("the scene library builds");
        Some((root, gpu, library, renderer))
    }

    fn complete_recovery(library: &mut Library, renderer: &mut Renderer, gpu: &Gpu, budget: u64) {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            gpu.poll_events();
            match library
                .poll_recovery(renderer, budget)
                .expect("the recovered library advances")
            {
                dome_asset::RecoveryProgress::Completed => break,
                dome_asset::RecoveryProgress::Pending => {}
            }
            assert!(Instant::now() < deadline, "the asset library recovers");
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    #[test]
    fn device_loss_recovery_restores_uploads_and_resumes_failed_bakes() {
        use dome_schema::Assets;
        let Some((root, gpu, mut library, mut renderer)) = recovery_fixture("base") else {
            return;
        };
        assert_eq!(library.recovery_state(), dome_asset::RecoveryState::Idle);
        gpu.device().destroy();
        let failure = library
            .recover(&mut renderer)
            .expect_err("a lost device refuses the asset recovery");
        assert!(failure.contains("lost"), "{failure}");
        assert!(matches!(
            library.recovery_state(),
            dome_asset::RecoveryState::Failed(_)
        ));
        assert_eq!(library.recovery_stats().failed, 1);
        let fresh = match dome_gpu::Gpu::open(&GpuRequest::default()) {
            Ok(gpu) => gpu,
            Err(error) => panic!("a fresh graphics device opens after loss: {error}"),
        };
        let mut recovered = Renderer::new(&fresh, TextureFormat::Rgba8Unorm)
            .unwrap_or_else(|failure| panic!("{failure}"));
        library
            .recover(&mut recovered)
            .expect("the fresh device restores the asset library");
        assert_eq!(
            library.recovery_state(),
            dome_asset::RecoveryState::Recovering
        );
        assert_eq!(
            library
                .poll_recovery(&mut recovered, 1)
                .expect("a tiny recovery budget advances a row"),
            dome_asset::RecoveryProgress::Pending
        );
        assert!(library.recovery_pending() > 0);
        complete_recovery(&mut library, &mut recovered, &fresh, 1 << 20);
        assert_eq!(
            library.recovery_state(),
            dome_asset::RecoveryState::Recovered
        );
        let stats = library.recovery_stats();
        assert_eq!(stats.attempts, 2);
        assert_eq!(stats.failed, 1);
        assert_eq!(stats.resumed, 1);
        assert_eq!(stats.completed, 1);
        assert!(stats.textures >= 1);
        assert!(stats.meshes >= 1);
        assert_eq!(stats.environments, 1);
        assert_eq!(stats.bakes_resumed, 1);
        assert_eq!(library.recovery_pending(), 0);
        assert!(library.residency().bytes > 0);
        let environment = library.environment("sky");
        assert_eq!(
            environment.levels,
            dome_render::environment::SPECULAR_LEVELS
        );
        assert_eq!(
            environment.radiance.mip_count(),
            dome_render::environment::SPECULAR_LEVELS
        );
        assert!(recovered.bake_stats().completed >= 1);
        assert_eq!(
            recovered.bake_stats().started,
            1,
            "a budgeted recovery keeps one in flight bake"
        );
        assert_ne!(library.mesh("cube"), library.mesh("missing"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn recovery_resumes_interrupted_bakes_and_counts_skipped_work() {
        let Some((root, gpu, mut library, _renderer)) = recovery_fixture("resume") else {
            return;
        };
        gpu.device().destroy();
        let fresh = match dome_gpu::Gpu::open(&GpuRequest::default()) {
            Ok(gpu) => gpu,
            Err(error) => panic!("a fresh graphics device opens after loss: {error}"),
        };
        let mut recovered = Renderer::new(&fresh, TextureFormat::Rgba8Unorm)
            .unwrap_or_else(|failure| panic!("{failure}"));
        library
            .recover(&mut recovered)
            .expect("the fresh device starts recovery");
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            fresh.poll_events();
            match library
                .poll_recovery(&mut recovered, 1 << 16)
                .expect("the recovery advances before interruption")
            {
                dome_asset::RecoveryProgress::Pending => {}
                dome_asset::RecoveryProgress::Completed => {
                    panic!("the recovery completes before the injected bake failure")
                }
            }
            let stats = library.recovery_stats();
            if stats.textures >= 1 && stats.meshes >= 1 && stats.environments == 0 {
                break;
            }
            assert!(Instant::now() < deadline, "the asset recovery progresses");
        }
        let pending = library.recovery_pending();
        fresh
            .device()
            .inject_validation_failure("injected recovery bake failure");
        let failure = library
            .poll_recovery(&mut recovered, 1 << 16)
            .expect_err("the injected validation failure interrupts recovery");
        assert!(
            failure.contains("injected recovery bake failure"),
            "{failure}"
        );
        assert!(matches!(
            library.recovery_state(),
            dome_asset::RecoveryState::Failed(_)
        ));
        assert_eq!(library.recovery_pending(), pending);
        assert_eq!(library.recovery_stats().failed, 1);
        let resumed = library.recovery_stats().resumed;
        let skipped = library.recovery_stats().skipped;
        library
            .recover(&mut recovered)
            .expect("the healthy device resumes the interrupted recovery");
        let stats = library.recovery_stats();
        assert_eq!(stats.resumed, resumed + 1);
        assert!(stats.skipped > skipped, "resume skips preserved work");
        complete_recovery(&mut library, &mut recovered, &fresh, 1 << 20);
        let stats = library.recovery_stats();
        assert_eq!(stats.completed, 1);
        assert!(stats.textures >= 1);
        assert!(stats.meshes >= 1);
        assert_eq!(stats.environments, 1);
        assert_eq!(stats.bakes_resumed, 1);
        assert_eq!(library.recovery_pending(), 0);
        assert_eq!(
            recovered.failure_stats().last_point(),
            Some(dome_render::SubmitPoint::Environment)
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn recovery_jobs_survive_a_second_device_loss_mid_transfer() {
        let Some((root, gpu, mut library, _renderer)) = recovery_fixture("twice") else {
            return;
        };
        gpu.device().destroy();
        let fresh = match dome_gpu::Gpu::open(&GpuRequest::default()) {
            Ok(gpu) => gpu,
            Err(error) => panic!("a fresh graphics device opens after loss: {error}"),
        };
        let mut recovered = Renderer::new(&fresh, TextureFormat::Rgba8Unorm)
            .unwrap_or_else(|failure| panic!("{failure}"));
        library
            .recover(&mut recovered)
            .expect("the first fresh device starts recovery");
        assert_eq!(
            library
                .poll_recovery(&mut recovered, 1)
                .expect("a tiny budget leaves the upload in flight"),
            dome_asset::RecoveryProgress::Pending
        );
        let pending = library.recovery_pending();
        assert!(pending > 0);
        fresh.device().destroy();
        fresh.poll_events();
        let third = match dome_gpu::Gpu::open(&GpuRequest::default()) {
            Ok(gpu) => gpu,
            Err(error) => panic!("a third graphics device opens after loss: {error}"),
        };
        let mut final_renderer = Renderer::new(&third, TextureFormat::Rgba8Unorm)
            .unwrap_or_else(|failure| panic!("{failure}"));
        library
            .recover(&mut final_renderer)
            .expect("the third device resumes the preserved recovery jobs");
        assert_eq!(
            library.recovery_state(),
            dome_asset::RecoveryState::Recovering
        );
        assert!(library.recovery_pending() >= pending);
        complete_recovery(&mut library, &mut final_renderer, &third, 1 << 20);
        let stats = library.recovery_stats();
        assert_eq!(stats.completed, 1);
        assert_eq!(stats.environments, 1);
        assert_eq!(stats.bakes_resumed, 1);
        assert!(stats.textures >= 1);
        assert!(stats.meshes >= 1);
        assert_eq!(library.recovery_pending(), 0);
        assert!(library.residency().bytes > 0);
        assert!(final_renderer.bake_stats().completed >= 1);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn multi_view_layouts_render_split_and_stereo_screenshots() {
        match dome_gpu::Gpu::open(&GpuRequest::default()) {
            Ok(_) => {}
            Err(GpuUnavailable::NoAdapter(_) | GpuUnavailable::NoDevice(_)) => return,
            Err(error) => panic!("{error}"),
        }
        let split = screenshot_views(Some(ViewLayout::Columns), None, "split");
        let mut images = dome_image::Images::decode(
            &split,
            "the split screenshot",
            dome_image::DecodeLimit::of(4096),
            dome_image::Spaces::SRGB,
        )
        .expect("the split screenshot decodes");
        let image = images.take(dome_image::ColorSpace::Srgb);
        assert_eq!((image.width(), image.height()), (64, 32));
        let rgba = image.rgba();
        let left = pixel_bytes(rgba, 64, 16, 16);
        let right = pixel_bytes(rgba, 64, 48, 16);
        let corner = pixel_bytes(rgba, 64, 1, 1);
        let right_corner = pixel_bytes(rgba, 64, 62, 1);
        assert_ne!(
            left, corner,
            "the first camera renders the cube in its column"
        );
        assert_eq!(
            right, right_corner,
            "the second camera faces away from the cube"
        );

        let stereo = screenshot_views(None, Some(ViewLayout::Stereo { separation: 0.5 }), "stereo");
        let mut images = dome_image::Images::decode(
            &stereo,
            "the stereo screenshot",
            dome_image::DecodeLimit::of(4096),
            dome_image::Spaces::SRGB,
        )
        .expect("the stereo screenshot decodes");
        let image = images.take(dome_image::ColorSpace::Srgb);
        assert_eq!((image.width(), image.height()), (64, 32));
        let rgba = image.rgba();
        let background = pixel_bytes(rgba, 64, 1, 1);
        let left = pixel_bytes(rgba, 64, 16, 16);
        let right = pixel_bytes(rgba, 64, 48, 16);
        assert_ne!(left, background, "the left eye renders the cube");
        assert_ne!(right, background, "the right eye renders the cube");
        let differs = (0..32).any(|y| {
            (0..32).any(|x| pixel_bytes(rgba, 64, x, y) != pixel_bytes(rgba, 64, x + 32, y))
        });
        assert!(differs, "the stereo eyes see distinct parallax");
    }
}
