use crate::cache::Cache;
use crate::commit::SubmissionId;
use crate::event::{EventLog, GpuEvent, GpuEventCursor};
use crate::failure::GpuFailure;
use crate::pipeline_cache::{
    PIPELINE_CACHE_LIMIT, PIPELINE_CACHE_VERSION, PipelineCacheStats, PipelineStore, default_root,
};
use crate::surface::Surface;
use std::collections::BTreeSet;
#[cfg(feature = "testing")]
use std::collections::VecDeque;
use std::fmt::{self, Display, Formatter};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex, Weak};
use std::time::Duration;

pub use wgpu::PowerPreference;
pub use wgpu::SubmissionIndex;

pub const REQUIRED_FEATURES: wgpu::Features = wgpu::Features::TEXTURE_BINDING_ARRAY
    .union(wgpu::Features::SAMPLED_TEXTURE_AND_STORAGE_BUFFER_ARRAY_NON_UNIFORM_INDEXING)
    .union(wgpu::Features::PARTIALLY_BOUND_BINDING_ARRAY)
    .union(wgpu::Features::INDIRECT_FIRST_INSTANCE);

pub const OPTIONAL_FEATURES: wgpu::Features =
    wgpu::Features::TEXTURE_COMPRESSION_BC.union(wgpu::Features::TEXTURE_COMPRESSION_ASTC);

const CACHEABLE_FEATURES: wgpu::Features = OPTIONAL_FEATURES.union(wgpu::Features::PIPELINE_CACHE);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Compression {
    pub bc: bool,
    pub astc: bool,
}

impl Compression {
    pub fn supports(&self, format: wgpu::TextureFormat) -> bool {
        match format {
            wgpu::TextureFormat::Bc1RgbaUnorm
            | wgpu::TextureFormat::Bc1RgbaUnormSrgb
            | wgpu::TextureFormat::Bc2RgbaUnorm
            | wgpu::TextureFormat::Bc2RgbaUnormSrgb
            | wgpu::TextureFormat::Bc3RgbaUnorm
            | wgpu::TextureFormat::Bc3RgbaUnormSrgb
            | wgpu::TextureFormat::Bc4RUnorm
            | wgpu::TextureFormat::Bc4RSnorm
            | wgpu::TextureFormat::Bc5RgUnorm
            | wgpu::TextureFormat::Bc5RgSnorm
            | wgpu::TextureFormat::Bc6hRgbUfloat
            | wgpu::TextureFormat::Bc6hRgbFloat
            | wgpu::TextureFormat::Bc7RgbaUnorm
            | wgpu::TextureFormat::Bc7RgbaUnormSrgb => self.bc,
            wgpu::TextureFormat::Astc { .. } => self.astc,
            _ => true,
        }
    }
}

#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub struct GpuRequest {
    pub power: PowerPreference,
    pub timestamps: bool,
    pub pipeline_cache: Option<PathBuf>,
    pub pipeline_cache_limit: u64,
}

impl GpuRequest {
    fn features(&self) -> wgpu::Features {
        let timestamps = if self.timestamps {
            wgpu::Features::TIMESTAMP_QUERY
        } else {
            wgpu::Features::empty()
        };
        REQUIRED_FEATURES | timestamps
    }
}

impl Default for GpuRequest {
    fn default() -> Self {
        Self {
            power: PowerPreference::HighPerformance,
            timestamps: false,
            pipeline_cache: None,
            pipeline_cache_limit: PIPELINE_CACHE_LIMIT,
        }
    }
}

#[derive(Clone, Debug)]
pub enum GpuUnavailable {
    NoSurface(String),
    NoAdapter(String),
    NoDevice(String),
}

impl Display for GpuUnavailable {
    fn fmt(&self, out: &mut Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoSurface(reason) => write!(out, "a window opens no present surface: {reason}"),
            Self::NoAdapter(reason) => write!(out, "no graphics adapter: {reason}"),
            Self::NoDevice(reason) => write!(out, "the graphics adapter opens no device: {reason}"),
        }
    }
}

impl std::error::Error for GpuUnavailable {}

struct State {
    identity: u64,
    adapter: wgpu::Adapter,
    device: wgpu::Device,
    queue: wgpu::Queue,
    limits: wgpu::Limits,
    features: wgpu::Features,
    cache: Cache,
    pipelines: PipelineStore,
    events: EventLog,
    submissions: Mutex<Submissions>,
    #[cfg(feature = "testing")]
    injected: Mutex<VecDeque<String>>,
}

static NEXT_DEVICE: AtomicU64 = AtomicU64::new(1);

#[derive(Default)]
struct Submissions {
    next: u64,
    live: BTreeSet<u64>,
}

impl Submissions {
    fn open(&mut self) -> u64 {
        self.next = self.next.wrapping_add(1);
        self.live.insert(self.next);
        self.next
    }

    fn close(&mut self, id: u64) {
        assert!(
            self.live.remove(&id),
            "a submission closes the ticket {id} it never opened",
        );
    }

    fn open_ticket(&self, id: SubmissionId) -> bool {
        self.live.contains(&id.get())
    }
}

#[derive(Clone)]
pub struct Device {
    state: Arc<State>,
}

#[derive(Clone)]
pub struct Queue {
    device: Device,
}

pub(crate) type Recreate =
    Arc<dyn Fn() -> Result<wgpu::Surface<'static>, wgpu::CreateSurfaceError>>;

pub struct Gpu {
    device: Device,
    surface: Mutex<Option<wgpu::Surface<'static>>>,
    recreate: Option<Recreate>,
}

static INSTANCE: LazyLock<wgpu::Instance> = LazyLock::new(|| {
    wgpu::Instance::new(wgpu::InstanceDescriptor {
        backends: wgpu::Backends::VULKAN | wgpu::Backends::METAL,
        flags: wgpu::InstanceFlags::default(),
        memory_budget_thresholds: Default::default(),
        backend_options: Default::default(),
        display: None,
    })
});

type Registration = (GpuRequest, Weak<State>);

static REGISTRY: LazyLock<Mutex<Vec<Registration>>> = LazyLock::new(|| Mutex::new(Vec::new()));

pub(crate) fn instance() -> &'static wgpu::Instance {
    &INSTANCE
}

impl Gpu {
    pub fn open(request: &GpuRequest) -> Result<Self, GpuUnavailable> {
        let mut registry = REGISTRY
            .lock()
            .expect("the shared device registry is never poisoned");
        registry.retain(|(_, state)| state.strong_count() > 0);
        if let Some(state) = registry
            .iter()
            .filter(|(origin, _)| origin == request)
            .filter_map(|(_, state)| state.upgrade())
            .find(|state| !state.events.device_lost())
        {
            return Ok(Self {
                device: Device { state },
                surface: Mutex::new(None),
                recreate: None,
            });
        }
        let device = Device::open(request, None)?;
        registry.push((request.clone(), Arc::downgrade(&device.state)));
        Ok(Self {
            device,
            surface: Mutex::new(None),
            recreate: None,
        })
    }

    pub fn open_window<W>(request: &GpuRequest, target: W) -> Result<Self, GpuUnavailable>
    where
        W: Into<wgpu::SurfaceTarget<'static>> + Clone + 'static,
    {
        let instance = instance();
        let held = target.clone();
        let surface = crate::surface::create(instance, target)
            .map_err(|error| GpuUnavailable::NoSurface(error.to_string()))?;
        let device = Device::open(request, Some(&surface))?;
        Ok(Self {
            device,
            surface: Mutex::new(Some(surface)),
            recreate: Some(Arc::new(move || {
                crate::surface::create(instance, held.clone())
            })),
        })
    }

    pub fn device(&self) -> &Device {
        &self.device
    }

    pub fn poll_events(&self) {
        self.queue().poll_events();
    }

    pub fn queue(&self) -> Queue {
        Queue {
            device: self.device.clone(),
        }
    }

    pub fn limits(&self) -> &wgpu::Limits {
        self.device.limits()
    }

    pub fn features(&self) -> wgpu::Features {
        self.device.features()
    }

    pub fn events(&self) -> GpuEventCursor {
        self.device.events()
    }

    pub fn surface(&self, width: u32, height: u32) -> Surface {
        let recreate = self
            .recreate
            .clone()
            .expect("a swapchain device recreates its surface");
        let native = match self
            .surface
            .lock()
            .expect("a present surface is never poisoned")
            .take()
        {
            Some(native) => native,
            None => (recreate)()
                .unwrap_or_else(|error| panic!("the present surface reopens its window: {error}")),
        };
        Surface::new(
            self.device.clone(),
            native,
            Arc::clone(&recreate),
            width,
            height,
        )
    }
}

impl Device {
    fn open(
        request: &GpuRequest,
        surface: Option<&wgpu::Surface<'static>>,
    ) -> Result<Self, GpuUnavailable> {
        let instance = instance();
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: request.power,
            force_fallback_adapter: false,
            compatible_surface: surface,
            apply_limit_buckets: false,
        }))
        .map_err(|error| GpuUnavailable::NoAdapter(error.to_string()))?;
        let offered = adapter.features();
        if !offered.contains(REQUIRED_FEATURES) {
            return Err(GpuUnavailable::NoAdapter(format!(
                "the adapter offers no resource tables: {offered:?}",
            )));
        }
        if request.timestamps && !offered.contains(wgpu::Features::TIMESTAMP_QUERY) {
            return Err(GpuUnavailable::NoAdapter(format!(
                "the adapter offers no query timestamps: {offered:?}",
            )));
        }
        let limits = adapter.limits();
        if limits.max_binding_array_elements_per_shader_stage == 0
            || limits.max_binding_array_sampler_elements_per_shader_stage == 0
        {
            return Err(GpuUnavailable::NoAdapter(format!(
                "the adapter binds no resource tables: {limits:?}"
            )));
        }
        let required = request.features() | (offered & CACHEABLE_FEATURES);
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("dome"),
            required_features: required,
            required_limits: limits.clone(),
            ..Default::default()
        }))
        .map_err(|error| GpuUnavailable::NoDevice(error.to_string()))?;
        let adapter_info = adapter.get_info();
        let adapter_key = wgpu::util::pipeline_cache_key(&adapter_info);
        let cache_root = request.pipeline_cache.clone().or_else(default_root);
        let pipelines = match adapter_key {
            Some(key)
                if required.contains(wgpu::Features::PIPELINE_CACHE) && cache_root.is_some() =>
            {
                PipelineStore::new(
                    cache_root,
                    format!(
                        "{key}|{:?}|{}|{}|{}|{}",
                        adapter_info.backend,
                        adapter_info.driver,
                        adapter_info.driver_info,
                        adapter_info.vendor,
                        adapter_info.device,
                    ),
                    PIPELINE_CACHE_VERSION,
                    request.pipeline_cache_limit,
                )
            }
            _ => PipelineStore::new(
                None,
                String::new(),
                PIPELINE_CACHE_VERSION,
                request.pipeline_cache_limit,
            ),
        };
        let events = EventLog::default();
        let lost = events.clone();
        device.set_device_lost_callback(move |reason, message| {
            lost.emit(GpuEvent::DeviceLost { reason, message });
        });
        let raised = events.clone();
        device.on_uncaptured_error(Arc::new(move |error| {
            raised.emit(GpuEvent::Fault(format!("wgpu: {error}")));
        }));
        Ok(Self {
            state: Arc::new(State {
                identity: NEXT_DEVICE.fetch_add(1, Ordering::Relaxed),
                adapter,
                device,
                queue,
                limits,
                features: required,
                cache: Cache::default(),
                pipelines,
                events,
                submissions: Mutex::default(),
                #[cfg(feature = "testing")]
                injected: Mutex::default(),
            }),
        })
    }

    pub fn limits(&self) -> &wgpu::Limits {
        &self.state.limits
    }

    pub(crate) fn open_submission(&self) -> SubmissionId {
        let id = self
            .state
            .submissions
            .lock()
            .expect("the submission register is never poisoned")
            .open();
        SubmissionId::new(id)
    }

    pub(crate) fn close_submission(&self, id: SubmissionId) {
        self.state
            .submissions
            .lock()
            .expect("the submission register is never poisoned")
            .close(id.get());
    }

    pub(crate) fn submission_open(&self, id: SubmissionId) -> bool {
        self.state
            .submissions
            .lock()
            .expect("the submission register is never poisoned")
            .open_ticket(id)
    }

    pub fn features(&self) -> wgpu::Features {
        self.state.features
    }

    pub fn compression(&self) -> Compression {
        Compression {
            bc: self
                .state
                .features
                .contains(wgpu::Features::TEXTURE_COMPRESSION_BC),
            astc: self
                .state
                .features
                .contains(wgpu::Features::TEXTURE_COMPRESSION_ASTC),
        }
    }

    pub fn timestamps(&self) -> bool {
        self.state
            .features
            .contains(wgpu::Features::TIMESTAMP_QUERY)
    }

    pub fn pipeline_cache_stats(&self) -> PipelineCacheStats {
        self.state.pipelines.stats()
    }

    pub fn pipeline_cache_enabled(&self) -> bool {
        self.state.pipelines.enabled()
    }

    pub fn prewarm_pipelines(&self) {
        self.state.pipelines.start_prewarm();
    }

    pub fn wait_pipeline_prewarm(&self) {
        self.state.pipelines.wait_prewarm();
    }

    #[cfg(feature = "testing")]
    pub fn pause_pipeline_prewarm(&self) {
        self.state.pipelines.pause_prewarm();
    }

    #[cfg(feature = "testing")]
    pub fn resume_pipeline_prewarm(&self) {
        self.state.pipelines.resume_prewarm();
    }

    pub fn events(&self) -> GpuEventCursor {
        self.state.events.cursor()
    }

    pub fn lost(&self) -> bool {
        self.state.events.device_lost()
    }

    pub fn destroy(&self) {
        self.state.device.destroy();
        self.emit(GpuEvent::DeviceLost {
            reason: wgpu::DeviceLostReason::Destroyed,
            message: String::new(),
        });
    }

    pub(crate) fn emit(&self, event: GpuEvent) {
        self.state.events.emit(event);
    }

    pub(crate) fn raise(&self, message: impl Into<String>) -> GpuFailure {
        let message = message.into();
        if self.lost() {
            return GpuFailure::DeviceLost(message);
        }
        self.emit(GpuEvent::Fault(message.clone()));
        GpuFailure::Fault(message)
    }

    pub fn identity(&self) -> u64 {
        self.state.identity
    }

    #[cfg(feature = "testing")]
    pub fn inject_validation_failure(&self, message: impl Into<String>) {
        self.state
            .injected
            .lock()
            .expect("a failure injection queue is never poisoned")
            .push_back(message.into());
    }

    #[cfg(feature = "testing")]
    pub(crate) fn take_injected_failure(&self) -> Option<String> {
        self.state
            .injected
            .lock()
            .expect("a failure injection queue is never poisoned")
            .pop_front()
    }

    pub fn binding_alignment(&self) -> u64 {
        u64::from(self.state.limits.min_storage_buffer_offset_alignment)
    }

    pub(crate) fn native(&self) -> &wgpu::Device {
        &self.state.device
    }

    pub(crate) fn native_queue(&self) -> &wgpu::Queue {
        &self.state.queue
    }

    pub(crate) fn adapter(&self) -> &wgpu::Adapter {
        &self.state.adapter
    }

    pub(crate) fn cache(&self) -> &Cache {
        &self.state.cache
    }

    pub(crate) fn pipelines(&self) -> &PipelineStore {
        &self.state.pipelines
    }

    pub(crate) fn same(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.state, &other.state)
    }
}

impl Queue {
    pub fn of(device: &Device) -> Self {
        Self {
            device: device.clone(),
        }
    }

    pub fn device(&self) -> &Device {
        &self.device
    }

    pub fn poll_events(&self) {
        if let Err(error) = self.poll(wgpu::PollType::Poll) {
            self.device
                .raise(format!("the graphics device processes its events: {error}"));
        }
    }

    fn poll(&self, poll: wgpu::PollType) -> Result<wgpu::PollStatus, wgpu::PollError> {
        self.device.native().poll(poll)
    }

    pub fn wait(&self, submission: SubmissionIndex, timeout: Duration) -> Result<(), GpuFailure> {
        match self.poll(wgpu::PollType::Wait {
            submission_index: Some(submission),
            timeout: Some(timeout),
        }) {
            Ok(_) => Ok(()),
            Err(wgpu::PollError::Timeout) => Err(self
                .device
                .raise(format!("a submission holds the queue for {timeout:?}"))),
            Err(error) => Err(self
                .device
                .raise(format!("a submission completes: {error}"))),
        }
    }

    pub fn complete(&self, submission: SubmissionIndex) -> Result<bool, GpuFailure> {
        match self.poll(wgpu::PollType::Wait {
            submission_index: Some(submission),
            timeout: Some(Duration::ZERO),
        }) {
            Ok(_) => Ok(true),
            Err(wgpu::PollError::Timeout) => Ok(false),
            Err(error) => Err(self
                .device
                .raise(format!("a submission completes: {error}"))),
        }
    }

    pub(crate) fn native(&self) -> &wgpu::Queue {
        self.device.native_queue()
    }
}
