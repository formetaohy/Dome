use crate::journal::{Journal, JournalStep, state_digest};
use crate::time::Time;
use dome_asset::{Change, Library, WaitOutcome, Watch};
use dome_audio::Audio;
use dome_ecs::{Entity, Schedule, System, World, capture, propagate, propagate_step};
use dome_gpu::{
    Gpu, GpuCondition, GpuEventCursor, GpuFailure, GpuRequest, Readback, Submission, Surface,
    Texture, TextureFormat, TextureUsages,
};
use dome_math::{Transform, Vec3};
use dome_render::{Camera, Lines, Renderer, Target};
use dome_scene::{Changed, Scene};
use dome_schema::{Registry, SceneSync};
use dome_window::{
    Event, Flow, FrameEdges, Handler, Input, Waker, Window, WindowConfig, run as run_window,
};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

#[derive(Clone)]
pub struct SceneConfig {
    pub path: PathBuf,
    pub root: PathBuf,
}

pub struct AppConfig {
    pub window: WindowConfig,
    pub gpu: GpuRequest,
    pub fixed_hz: f64,
    pub max_fixed_steps: u32,
    pub scene: Option<SceneConfig>,
    pub audio: bool,
    pub debug: bool,
    pub stats: bool,
    pub record: Option<PathBuf>,
    pub replay: Option<PathBuf>,
    pub registry: Arc<Registry>,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            window: WindowConfig::default(),
            gpu: GpuRequest::default(),
            fixed_hz: 60.0,
            max_fixed_steps: 8,
            scene: None,
            audio: true,
            debug: false,
            stats: false,
            record: None,
            replay: None,
            registry: Arc::new(Registry::default()),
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
    pub frame_delta: Option<Duration>,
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

pub struct App {
    world: World,
    fixed: Schedule,
    update: Schedule,
    startup: Vec<Startup>,
    reloads: Vec<Observer>,
    config: AppConfig,
    journal: Journal,
    replay: Option<Journal>,
    replayed: usize,
    fixed_step: Duration,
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
    shot_readback: Option<Readback>,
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
        let mut assets = Library::new();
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
                    assert!(
                        refresh.applied,
                        "the library adopts the assets of its scene: {}",
                        refresh.message(),
                    );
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
        })
    }

    fn unload(&mut self) {
        self.assets = Library::new();
        self.sync.invalidate();
        self.wanted = None;
        self.requested = None;
        self.deadline = None;
        self.abandoned = false;
        self.dirty.clear();
        self.changed_asset = false;
    }

    fn recover(
        &mut self,
        renderer: &mut Renderer,
        health: &GpuHealth<'_>,
        world: &mut World,
        load: AssetLoad,
    ) -> Result<(), String> {
        self.unload();
        self.recovering = true;
        if !load.blocking {
            assert!(
                self.assets.request(Arc::clone(&self.scene), &[]),
                "a recovered library loads its scene"
            );
            self.wanted = Some(Arc::clone(&self.scene));
            self.requested = Some(Arc::clone(&self.scene));
            self.deadline = Some(Instant::now() + load.timeout);
            return Ok(());
        }
        let outcome = self.assets.refresh(
            Arc::clone(&self.scene),
            renderer,
            ASSET_UPLOAD_BYTES,
            Instant::now() + load.timeout,
            || health.unhealthy(),
        );
        match outcome {
            WaitOutcome::Ready(refresh) => {
                assert!(
                    refresh.applied,
                    "a recovered library adopts the assets of its scene: {}",
                    refresh.message(),
                );
                if !refresh.errors.is_empty() {
                    self.messages.push(refresh.message());
                }
                self.sync
                    .sync(&self.scene, world, &self.assets, &Changed::none());
                self.assets.retire(renderer);
                for (_, probe) in world.iter_mut::<dome_render::CaptureProbe>() {
                    probe.forget();
                }
                self.recovering = false;
                Ok(())
            }
            WaitOutcome::Timeout => Err(format!(
                "the scene {} recovers its assets within {:?}",
                self.path.display(),
                load.timeout,
            )),
            WaitOutcome::Cancelled => Err(format!(
                "the scene {} recovers its assets while its device holds",
                self.path.display(),
            )),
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
        self.reconcile(world);
        if let Some(report) = self.watch.changed() {
            if let Some(errors) = report.errors
                && !errors.is_empty()
            {
                self.messages.push(errors.join("; "));
            }
            let change = report.change;
            self.renew = true;
            self.change.absorb(change);
            self.changed_asset |= change.asset;
            self.dirty.extend(report.paths);
            if change.scene || change.prefab || change.model {
                match Scene::load(&self.path, self.root.clone(), registry.clone()) {
                    Ok(scene) => self.wanted = Some(Arc::new(scene)),
                    Err(error) => {
                        self.messages.push(format!("reload: {error}"));
                        return Some(self.reloaded());
                    }
                }
            }
        }
        if !self.assets.loading() && (self.changed_asset || self.wanted.is_some()) {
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
                WaitOutcome::Timeout => panic!(
                    "the scene {} reloads its assets within {:?}",
                    self.path.display(),
                    load.timeout,
                ),
                WaitOutcome::Cancelled => {
                    self.abandon(format!(
                        "the scene {} stops loading its assets while its device fails",
                        self.path.display(),
                    ));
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
                        self.abandon(format!(
                            "the scene {} loads its assets within {:?}",
                            self.path.display(),
                            load.timeout,
                        ));
                        return Some(self.reloaded());
                    }
                    return None;
                }
            }
        };
        let failed = self.requested.take();
        if !refresh.applied {
            assert!(
                !self.recovering,
                "the scene {} adopts the assets it recovers: {}",
                self.path.display(),
                refresh.message(),
            );
            assert!(
                self.sync.applied().is_some(),
                "the library adopts the assets of its scene: {}",
                refresh.message(),
            );
            if wanted_revision(self.wanted.as_ref()) == wanted_revision(failed.as_ref()) {
                self.wanted = None;
            }
            self.messages.push(refresh.message());
            return Some(self.reloaded());
        }
        let requested = failed.expect("a polled refresh completes the request the scene made");
        if !refresh.errors.is_empty() {
            self.messages.push(refresh.message());
        }
        let recovered = std::mem::take(&mut self.recovering);
        let changed = recovered
            || self.sync.applied().is_none()
            || requested.revision() != self.scene.revision()
            || refresh.changed.any();
        if changed {
            self.sync
                .sync(&requested, world, &self.assets, &refresh.changed);
            self.scene = Arc::clone(&requested);
            if recovered {
                for (_, probe) in world.iter_mut::<dome_render::CaptureProbe>() {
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

    fn abandon(&mut self, message: String) {
        self.assets.cancel();
        self.deadline = None;
        self.abandoned = true;
        self.messages.push(message);
        if !self.recovering {
            self.wanted = None;
            self.requested = None;
            self.changed_asset = false;
        }
    }

    fn reconcile(&mut self, world: &mut World) {
        if self.recovering || self.assets.loading() || self.sync.applied().is_none() {
            return;
        }
        self.sync
            .sync(&self.scene, world, &self.assets, &Changed::none());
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

fn wanted_revision(scene: Option<&Arc<Scene>>) -> Option<u64> {
    scene.map(|held| held.revision())
}

fn phase_of(world: &World) -> f32 {
    world.resource::<Time>().map_or(1.0, |time| time.alpha())
}

impl Session {
    fn window(window: &Window, request: &GpuRequest, profiling: bool) -> Self {
        let context = Gpu::open_window(request, window.target())
            .unwrap_or_else(|error| panic!("the engine opens its render device: {error}"));
        let (width, height) = window.size();
        let surface = context.surface(width, height);
        let format = surface.format();
        let events = context.events();
        let mut renderer = Renderer::new(&context, format);
        renderer.profile(profiling);
        Self {
            context,
            events,
            presentation: Presentation::Window(Box::new(surface)),
            renderer,
            shot: None,
            shot_readback: None,
            width,
            height,
            format,
        }
    }

    fn headless(width: u32, height: u32, request: &GpuRequest, profiling: bool) -> Self {
        assert!(
            width > 0 && height > 0,
            "a headless frame of {width} by {height} spans no target"
        );
        let context = Gpu::open(request)
            .unwrap_or_else(|error| panic!("the engine opens its render device: {error}"));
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
        let mut renderer = Renderer::new(&context, format);
        renderer.profile(profiling);
        Self {
            context,
            events,
            presentation: Presentation::Offscreen(Box::new(target)),
            renderer,
            shot: None,
            shot_readback: None,
            width,
            height,
            format,
        }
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
    ) -> Result<(), GpuFailure> {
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
            return Ok(());
        };
        self.width = frame.width();
        self.height = frame.height();
        if frame.format() != self.format {
            frame.discard();
            return Err(GpuFailure::SurfaceFormat);
        }
        self.renderer.set_interpolation(phase_of(world));
        self.renderer
            .render(world, Target::Surface(Box::new(frame)), clear, None);
        Ok(())
    }

    fn draw_headless(
        &mut self,
        world: &mut World,
        clear: [f32; 4],
        screenshot: bool,
    ) -> Option<Vec<u8>> {
        if let Some(readback) = self.shot_readback.as_mut() {
            match readback.take() {
                Ok(Some(bytes)) => {
                    self.shot_readback = None;
                    let shot = self
                        .shot
                        .as_ref()
                        .expect("a captured frame holds its target");
                    let rgba = shot.rgba(&bytes);
                    return Some(dome_image::encode(self.width, self.height, &rgba));
                }
                Ok(None) => return None,
                Err(failure) => panic!("{failure}"),
            }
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
                .render(world, Target::Texture(shot), clear, None);
            let shot = self
                .shot
                .as_ref()
                .expect("a captured frame holds its target");
            let device = self.context.device().clone();
            let mut readback =
                Readback::new(&device, "dome screenshot readback", shot.readback_bytes());
            let mut submission = Submission::new(&device, "dome screenshot");
            readback.copy_texture(&mut submission, shot);
            submission.submit(&self.context.queue());
            readback.begin();
            self.shot_readback = Some(readback);
            return None;
        }
        if let Presentation::Offscreen(texture) = &self.presentation {
            self.renderer.set_interpolation(phase_of(world));
            self.renderer
                .render(world, Target::Texture(texture.as_ref()), clear, None);
        }
        None
    }

    fn pending_shot(&self) -> bool {
        self.shot_readback.is_some()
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
    }

    fn fresh_world(fixed_hz: f64) -> World {
        let mut world = World::new();
        world.insert_resource(Time::new(fixed_hz));
        world.insert_resource(Input::default());
        world.insert_resource(FrameEdges::default());
        world.insert_resource(ClearColor::default());
        world.insert_resource(dome_physics::Gravity::default());
        world
    }

    pub fn with_config(mut config: AppConfig) -> Self {
        assert!(
            config.max_fixed_steps > 0,
            "an application steps no fixed system"
        );
        assert!(
            config.record.is_none() || config.replay.is_none(),
            "an application records a journal or replays one, not both",
        );
        config.gpu.timestamps |= config.stats;
        let world = Self::fresh_world(config.fixed_hz);
        let fixed_seconds = 1.0 / config.fixed_hz as f32;
        let fixed_delta = Duration::from_secs_f64(1.0 / config.fixed_hz);
        let mut fixed = Schedule::new();
        fixed.add(move |world: &mut World| dome_animation::advance(world, fixed_seconds));
        fixed.add(move |world: &mut World| dome_physics::step(world, fixed_seconds));
        let journal = Journal::new(fixed_delta);
        let replay = config.replay.as_ref().map(|path| {
            let held = Journal::load(path).unwrap_or_else(|error| panic!("{error}"));
            assert_eq!(
                held.fixed_nanos(),
                journal.fixed_nanos(),
                "the journal {} replays at {} nanoseconds where this application steps {}",
                path.display(),
                held.fixed_nanos(),
                journal.fixed_nanos(),
            );
            assert!(
                !held.steps().is_empty(),
                "the journal {} records no step",
                path.display(),
            );
            held
        });
        Self {
            world,
            fixed,
            update: Schedule::new(),
            startup: Vec::new(),
            reloads: Vec::new(),
            config,
            journal,
            replay,
            replayed: 0,
            fixed_step: fixed_delta,
            wake: None,
            session: None,
            live: None,
            reload: None,
            started: false,
            headless: false,
            startup_pending: false,
            occluded: false,
            loading_camera: None,
        }
    }

    pub fn world(&self) -> &World {
        &self.world
    }

    pub fn world_mut(&mut self) -> &mut World {
        &mut self.world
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

    pub fn run(self) -> Option<String> {
        assert!(
            self.config.record.is_none() && self.config.replay.is_none(),
            "an application records and replays its journal headlessly",
        );
        let config = self.config.window.clone();
        run_window(config, self).reload
    }

    pub fn run_headless(&mut self, config: HeadlessConfig) -> Option<Vec<u8>> {
        self.headless = true;
        self.config.audio = false;
        assert!(
            config.frames.is_none_or(|frames| frames > 0),
            "a headless run walks at least one frame"
        );
        assert!(
            config.asset_timeout > Duration::ZERO,
            "a headless run waits for its assets"
        );
        let mut session = Session::headless(
            config.width,
            config.height,
            &self.config.gpu,
            self.config.stats,
        );
        self.start(&mut session, true, config.asset_timeout);
        let fixed = self
            .world
            .resource::<Time>()
            .expect("an application keeps its time")
            .fixed_delta();
        let frame_delta = config.frame_delta.unwrap_or(fixed);
        let started = Instant::now();
        let mut frame = 0u64;
        let mut screenshot = None;
        loop {
            match session.events.condition() {
                GpuCondition::Healthy => {}
                GpuCondition::Lost => {
                    session = self.restart_headless(&config, session);
                    continue;
                }
                GpuCondition::Fault(message) => panic!("the graphics device fails: {message}"),
            }
            self.reload_scene(&mut session, config.asset_timeout);
            let loading = self.loading();
            if loading || session.pending_shot() {
                self.input_mut().resume();
            } else {
                self.step(frame_delta);
            }
            let exit = self.world.remove_resource::<Exit>().is_some();
            let clear = self
                .world
                .resource::<ClearColor>()
                .expect("an application keeps its clear color")
                .0;
            self.sync_debug();
            frame += 1;
            let last = exit || config.frames.is_some_and(|frames| frame >= frames);
            if let Some(png) =
                session.draw_headless(&mut self.world, clear, config.screenshot && last)
            {
                screenshot = Some(png);
            }
            dome_render::install_captures(&mut self.world, session.renderer.take_captures());
            self.print_stats(&mut session);
            if last && !(config.screenshot && session.pending_shot()) {
                match session.events.condition() {
                    GpuCondition::Healthy => break,
                    GpuCondition::Lost => {
                        session = self.restart_headless(&config, session);
                        continue;
                    }
                    GpuCondition::Fault(message) => {
                        panic!("the graphics device fails: {message}")
                    }
                }
            }
            if config.realtime {
                let next = started + frame_delta.mul_f64(frame as f64);
                let now = Instant::now();
                if next > now {
                    std::thread::sleep(next - now);
                }
            }
        }
        if let Some(path) = self.config.record.clone() {
            self.journal
                .write(&path)
                .unwrap_or_else(|error| panic!("{error}"));
        }
        screenshot
    }

    fn restart_headless(&mut self, config: &HeadlessConfig, previous: Session) -> Session {
        self.reopen(
            Session::headless(
                config.width,
                config.height,
                &self.config.gpu,
                self.config.stats,
            ),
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
        let health = GpuHealth {
            context: &session.context,
            events: &session.events,
        };
        live.recover(&mut session.renderer, &health, &mut self.world, load)?;
        self.live = Some(live);
        Ok(())
    }

    fn reopen(
        &mut self,
        mut session: Session,
        previous: Option<Session>,
        load: AssetLoad,
    ) -> Session {
        if let Some(live) = &mut self.live {
            live.unload();
        }
        drop(previous);
        if let Some(live) = self.live.take() {
            self.recover(&mut session, live, load)
                .unwrap_or_else(|error| panic!("{error}"));
        }
        session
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

    fn print_stats(&mut self, session: &mut Session) {
        if !self.config.stats {
            return;
        }
        let Some(stats) = session.renderer.take_stats() else {
            return;
        };
        let mut line = format!(
            "frame {} {}x{} gpu {:.2}ms draws {} batches {} instances {} triangles {}",
            stats.frame,
            stats.width,
            stats.height,
            stats.gpu_seconds() * 1e3,
            stats.draws,
            stats.batches,
            stats.instances,
            stats.triangles,
        );
        for pass in &stats.passes {
            line.push_str(&format!(" {} {:.2}ms", pass.label, pass.seconds * 1e3));
        }
        println!("{line}");
    }

    fn step(&mut self, real: Duration) {
        let replaying = self.replay.is_some();
        let recording = self.config.record.is_some();
        let real = if replaying || recording {
            self.fixed_step
        } else {
            real
        };
        let steps = self
            .world
            .resource_mut::<Time>()
            .expect("an application keeps its time")
            .advance(real, self.config.max_fixed_steps);
        if replaying || recording {
            assert_eq!(
                steps, 1,
                "a journaled application steps one fixed step per frame",
            );
        }
        let mut restore = None;
        let recorded = if replaying {
            self.replay_frame();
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
        if steps > 0 {
            self.world
                .resource_mut::<Time>()
                .expect("an application keeps its time")
                .enter_fixed();
        }
        for at in 0..steps {
            if at == 1 {
                self.world.insert_resource(FrameEdges::default());
            }
            capture(&mut self.world);
            self.fixed.run(&mut self.world);
            propagate_step(&mut self.world);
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
                self.verify_step(state_digest(&self.world));
            }
        }
        if let Some(edges) = restore {
            self.world.insert_resource(edges);
        }
        self.world
            .resource_mut::<Time>()
            .expect("an application keeps its time")
            .enter_update();
        self.update.run(&mut self.world);
        if let Some(collisions) = self.world.resource_mut::<dome_physics::Collisions>() {
            collisions.take_events();
        }
        propagate(&mut self.world);
        dome_audio::sync(&mut self.world);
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

    fn replay_frame(&mut self) {
        let (state, edges) = {
            let journal = self.replay.as_ref().expect("a replay holds its journal");
            let steps = journal.steps();
            let step = steps.get(self.replayed).unwrap_or_else(|| {
                panic!(
                    "a replay runs past the {} steps its journal records",
                    steps.len(),
                )
            });
            (step.input.clone(), step.edges.clone())
        };
        self.world.insert_resource(Input::from_state(state));
        self.world.insert_resource(edges);
    }

    fn verify_step(&mut self, digest: u64) {
        let Some(journal) = &self.replay else {
            return;
        };
        let steps = journal.steps();
        let expected = steps[self.replayed].digest;
        assert_eq!(
            digest, expected,
            "the step {} of a replay holds the state {digest:016x} where its journal records {expected:016x}",
            self.replayed,
        );
        self.replayed += 1;
        if self.replayed == steps.len() {
            self.world.insert_resource(Exit);
        }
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
    fn opened(&mut self, window: &Window, waker: Waker) {
        self.wake = Some(waker);
        self.occluded = false;
        let session = Session::window(window, &self.config.gpu, self.config.stats);
        if self.started {
            self.session = Some(self.reopen(
                session,
                None,
                AssetLoad {
                    blocking: false,
                    timeout: ASSET_TIMEOUT,
                },
            ));
            self.input_mut().handle(Event::Focused(window.has_focus()));
        } else {
            let mut session = session;
            self.start(&mut session, window.has_focus(), ASSET_TIMEOUT);
            self.session = Some(session);
        }
        self.input_mut().resume();
    }

    fn frame(&mut self, window: &Window, real: Duration) -> Flow {
        let Some(mut session) = self.session.take() else {
            return Flow::Continuous;
        };
        match session.events.condition() {
            GpuCondition::Healthy => {}
            GpuCondition::Lost => {
                self.recover_window(window, session);
                return Flow::Continuous;
            }
            GpuCondition::Fault(message) => panic!("the graphics device fails: {message}"),
        }
        match self.frame_session(&mut session, window, real) {
            Ok(flow) => {
                self.session = Some(session);
                flow
            }
            Err(GpuFailure::SurfaceOutdated | GpuFailure::SurfaceLost) => {
                if session.resurface(window) {
                    self.session = Some(session);
                } else {
                    self.recover_window(window, session);
                }
                Flow::Continuous
            }
            Err(GpuFailure::SurfaceFormat) => {
                self.recover_window(window, session);
                Flow::Continuous
            }
            Err(GpuFailure::Fault(message)) => panic!("the graphics device fails: {message}"),
        }
    }

    fn event(&mut self, _window: &Window, event: Event) {
        if let Event::Occluded(occluded) = &event {
            self.occluded = *occluded;
            self.input_mut().resume();
        }
        self.input_mut().handle(event);
    }

    fn suspended(&mut self, _window: &Window) {
        self.set_audio_paused(true);
        if let Some(live) = &mut self.live {
            live.unload();
        }
        self.session = None;
        self.input_mut().handle(Event::Focused(false));
    }

    fn closed(&mut self) {
        self.session = None;
    }
}

impl App {
    fn recover_window(&mut self, window: &Window, previous: Session) {
        let session = Session::window(window, &self.config.gpu, self.config.stats);
        self.session = Some(self.reopen(
            session,
            Some(previous),
            AssetLoad {
                blocking: false,
                timeout: ASSET_TIMEOUT,
            },
        ));
    }

    fn frame_session(
        &mut self,
        session: &mut Session,
        window: &Window,
        real: Duration,
    ) -> Result<Flow, GpuFailure> {
        self.reload_scene(session, ASSET_TIMEOUT);
        let (width, height) = window.size();
        if self.occluded || !window.spans_surface() {
            self.input_mut().resume();
            return Ok(Flow::Idle);
        }
        let loading = self.loading();
        self.set_audio_paused(loading);
        if loading {
            self.input_mut().resume();
        } else {
            self.step(real);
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
        session.draw_window(&mut self.world, clear, width, height)?;
        dome_render::install_captures(&mut self.world, session.renderer.take_captures());
        self.print_stats(session);
        Ok(if exit { Flow::Exit } else { Flow::Continuous })
    }
}

impl Default for App {
    fn default() -> Self {
        Self::new()
    }
}
