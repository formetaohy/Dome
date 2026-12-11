use crate::device::{Ending, OutputFormat, Render, Unavailable};
use std::ffi::c_void;
use std::mem::{offset_of, size_of};
use std::ptr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::Duration;

const COMPONENT_OUTPUT: u32 = u32::from_be_bytes(*b"auou");
const COMPONENT_APPLE: u32 = u32::from_be_bytes(*b"appl");
#[cfg(target_os = "macos")]
const COMPONENT_DEFAULT_OUTPUT: u32 = u32::from_be_bytes(*b"def ");
#[cfg(target_os = "ios")]
const COMPONENT_DEFAULT_OUTPUT: u32 = u32::from_be_bytes(*b"rioc");
const SCOPE_INPUT: u32 = 1;
const PROPERTY_STREAM_FORMAT: u32 = 8;
const PROPERTY_RENDER_CALLBACK: u32 = 23;
const FORMAT_LINEAR_PCM: u32 = u32::from_be_bytes(*b"lpcm");
const FLAG_FLOAT: u32 = 1;
const FLAG_PACKED: u32 = 1 << 3;
const SAMPLE_RATE: u32 = 48_000;
const CHANNELS: u32 = 2;
const MAX_BUFFERS: u32 = 8;
const BITS_PER_CHANNEL: u32 = 32;
const STOP_POLL: Duration = Duration::from_millis(10);

#[repr(C)]
struct ComponentDescription {
    component_type: u32,
    component_sub_type: u32,
    component_manufacturer: u32,
    component_flags: u32,
    component_flags_mask: u32,
}

#[repr(C)]
struct StreamDescription {
    sample_rate: f64,
    format_id: u32,
    format_flags: u32,
    bytes_per_packet: u32,
    frames_per_packet: u32,
    bytes_per_frame: u32,
    channels_per_frame: u32,
    bits_per_channel: u32,
    reserved: u32,
}

impl StreamDescription {
    fn stereo_float(sample_rate: u32) -> Self {
        let frame_bytes = CHANNELS * (BITS_PER_CHANNEL / 8);
        Self {
            sample_rate: f64::from(sample_rate),
            format_id: FORMAT_LINEAR_PCM,
            format_flags: FLAG_FLOAT | FLAG_PACKED,
            bytes_per_packet: frame_bytes,
            frames_per_packet: 1,
            bytes_per_frame: frame_bytes,
            channels_per_frame: CHANNELS,
            bits_per_channel: BITS_PER_CHANNEL,
            reserved: 0,
        }
    }

    fn accepted_rate(&self) -> Result<u32, Unavailable> {
        let frame_bytes = CHANNELS * (BITS_PER_CHANNEL / 8);
        let packed = self.format_flags & FLAG_PACKED != 0;
        let floats = self.format_flags & FLAG_FLOAT != 0;
        let rate = if self.sample_rate.is_finite()
            && self.sample_rate.fract() == 0.0
            && self.sample_rate >= 1.0
            && self.sample_rate <= f64::from(u32::MAX)
        {
            Some(self.sample_rate as u32)
        } else {
            None
        };
        if rate.is_none()
            || self.format_id != FORMAT_LINEAR_PCM
            || !packed
            || !floats
            || self.bytes_per_packet != frame_bytes
            || self.frames_per_packet != 1
            || self.bytes_per_frame != frame_bytes
            || self.channels_per_frame != CHANNELS
            || self.bits_per_channel != BITS_PER_CHANNEL
        {
            return Err(Unavailable::new(format!(
                "the audio output unit negotiates {} hertz, {} channels, {} bits, {} bytes per packet, {} frames per packet, {} bytes per frame and {:#x} flags",
                self.sample_rate,
                self.channels_per_frame,
                self.bits_per_channel,
                self.bytes_per_packet,
                self.frames_per_packet,
                self.bytes_per_frame,
                self.format_flags,
            )));
        }
        Ok(rate.expect("a negotiated rate that passed its checks names whole hertz"))
    }
}

#[repr(C)]
struct AudioBuffer {
    number_channels: u32,
    data_byte_size: u32,
    data: *mut c_void,
}

#[repr(C)]
struct AudioBufferList {
    number_buffers: u32,
    buffers: [AudioBuffer; 1],
}

type OutputCallback = unsafe extern "C" fn(
    *mut c_void,
    *mut u32,
    *const c_void,
    u32,
    u32,
    *mut AudioBufferList,
) -> i32;

#[repr(C)]
struct RenderCallback {
    input_proc: OutputCallback,
    input_proc_ref_con: *mut c_void,
}

#[link(name = "AudioToolbox", kind = "framework")]
unsafe extern "C" {
    fn AudioComponentFindNext(
        component: *mut c_void,
        description: *const ComponentDescription,
    ) -> *mut c_void;
    fn AudioComponentInstanceNew(component: *mut c_void, instance: *mut *mut c_void) -> i32;
    fn AudioComponentInstanceDispose(instance: *mut c_void) -> i32;
    fn AudioUnitSetProperty(
        unit: *mut c_void,
        property: u32,
        scope: u32,
        element: u32,
        data: *const c_void,
        size: u32,
    ) -> i32;
    fn AudioUnitGetProperty(
        unit: *mut c_void,
        property: u32,
        scope: u32,
        element: u32,
        data: *mut c_void,
        size: *mut u32,
    ) -> i32;
    fn AudioUnitInitialize(unit: *mut c_void) -> i32;
    fn AudioUnitUninitialize(unit: *mut c_void) -> i32;
    fn AudioOutputUnitStart(unit: *mut c_void) -> i32;
    fn AudioOutputUnitStop(unit: *mut c_void) -> i32;
}

pub struct Session {
    unit: *mut c_void,
    format: OutputFormat,
}

impl Session {
    pub fn open() -> Result<Self, Unavailable> {
        let description = ComponentDescription {
            component_type: COMPONENT_OUTPUT,
            component_sub_type: COMPONENT_DEFAULT_OUTPUT,
            component_manufacturer: COMPONENT_APPLE,
            component_flags: 0,
            component_flags_mask: 0,
        };
        let component = unsafe { AudioComponentFindNext(ptr::null_mut(), &description) };
        if component.is_null() {
            return Err(Unavailable::new(
                "the system holds no default audio output unit",
            ));
        }
        let mut unit: *mut c_void = ptr::null_mut();
        let created = unsafe { AudioComponentInstanceNew(component, &mut unit) };
        if created != 0 || unit.is_null() {
            return Err(Unavailable::new(format!(
                "the default audio output unit opens: {created}",
            )));
        }
        let mut session = Self {
            unit,
            format: OutputFormat::new(SAMPLE_RATE, 2),
        };
        session.describe(SAMPLE_RATE)?;
        let status = unsafe { AudioUnitInitialize(session.unit) };
        if status != 0 {
            return Err(Unavailable::new(format!(
                "the audio output unit initializes: {status}",
            )));
        }
        let negotiated = session.negotiated().and_then(|held| held.accepted_rate());
        let _ = unsafe { AudioUnitUninitialize(session.unit) };
        session.format = OutputFormat::new(negotiated?, 2);
        Ok(session)
    }

    pub fn format(&self) -> OutputFormat {
        self.format
    }

    fn describe(&self, sample_rate: u32) -> Result<(), Unavailable> {
        let description = StreamDescription::stereo_float(sample_rate);
        let status = unsafe {
            AudioUnitSetProperty(
                self.unit,
                PROPERTY_STREAM_FORMAT,
                SCOPE_INPUT,
                0,
                (&description as *const StreamDescription).cast(),
                size_of::<StreamDescription>() as u32,
            )
        };
        if status != 0 {
            return Err(Unavailable::new(format!(
                "the audio output unit accepts a stereo float stream: {status}",
            )));
        }
        Ok(())
    }

    fn negotiated(&self) -> Result<StreamDescription, Unavailable> {
        let mut held = StreamDescription::stereo_float(SAMPLE_RATE);
        let mut size = size_of::<StreamDescription>() as u32;
        let status = unsafe {
            AudioUnitGetProperty(
                self.unit,
                PROPERTY_STREAM_FORMAT,
                SCOPE_INPUT,
                0,
                (&mut held as *mut StreamDescription).cast(),
                &mut size,
            )
        };
        if status != 0 || size as usize != size_of::<StreamDescription>() {
            return Err(Unavailable::new(format!(
                "the audio output unit reports a stream format of {size} bytes: {status}",
            )));
        }
        Ok(held)
    }

    pub fn play(self, render: &mut Render, stop: &AtomicBool, ready: &dyn Fn()) -> Ending {
        if let Err(error) = self.describe(self.format.sample_rate()) {
            return Ending::Device(error);
        }
        let failed = render.failure();
        let violated = render.violation();
        let callback = RenderCallback {
            input_proc: output,
            input_proc_ref_con: (render as *mut Render).cast(),
        };
        let status = unsafe {
            AudioUnitSetProperty(
                self.unit,
                PROPERTY_RENDER_CALLBACK,
                SCOPE_INPUT,
                0,
                (&callback as *const RenderCallback).cast(),
                size_of::<RenderCallback>() as u32,
            )
        };
        if status != 0 {
            return Ending::Device(Unavailable::new(format!(
                "the audio output unit accepts a render callback: {status}",
            )));
        }
        let status = unsafe { AudioUnitInitialize(self.unit) };
        if status != 0 {
            return Ending::Device(Unavailable::new(format!(
                "the audio output unit initializes: {status}",
            )));
        }
        let negotiated = self
            .negotiated()
            .and_then(|held| held.accepted_rate())
            .and_then(|rate| {
                if rate == self.format.sample_rate() {
                    Ok(())
                } else {
                    Err(Unavailable::new(format!(
                        "the audio output unit renegotiates {rate} hertz where it negotiated {} hertz at open",
                        self.format.sample_rate(),
                    )))
                }
            });
        if let Err(error) = negotiated {
            let _ = unsafe { AudioUnitUninitialize(self.unit) };
            return Ending::Device(error);
        }
        let status = unsafe { AudioOutputUnitStart(self.unit) };
        if status != 0 {
            let _ = unsafe { AudioUnitUninitialize(self.unit) };
            return Ending::Device(Unavailable::new(format!(
                "the audio output unit starts: {status}",
            )));
        }
        ready();
        while !stop.load(Ordering::Acquire) {
            if failed.load(Ordering::Acquire) {
                break;
            }
            thread::sleep(STOP_POLL);
        }
        let _ = unsafe { AudioOutputUnitStop(self.unit) };
        let _ = unsafe { AudioUnitUninitialize(self.unit) };
        let ending = if violated.load(Ordering::Acquire) {
            Ending::Device(Unavailable::new(render.violated()))
        } else if failed.load(Ordering::Acquire) {
            Ending::Callback(render.reason())
        } else {
            Ending::Stopped
        };
        ending
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = unsafe { AudioComponentInstanceDispose(self.unit) };
    }
}

unsafe extern "C" fn output(
    ref_con: *mut c_void,
    _flags: *mut u32,
    _time: *const c_void,
    _bus: u32,
    frames: u32,
    data: *mut AudioBufferList,
) -> i32 {
    if ref_con.is_null() || data.is_null() || frames == 0 {
        return 0;
    }
    let render = unsafe { &mut *ref_con.cast::<Render>() };
    let Some(block) = (unsafe { interleaved(data, frames) }) else {
        unsafe { silence(data) };
        render.reject(frames, unsafe { (*data).number_buffers });
        return 0;
    };
    let mixed = render.mix(block);
    let bytes = (block.len() * size_of::<f32>()) as u32;
    unsafe { (*buffer_at(data, 0)).data_byte_size = bytes };
    if mixed { 0 } else { 1 }
}

fn buffer_at(list: *mut AudioBufferList, index: usize) -> *mut AudioBuffer {
    let base = list.cast::<u8>();
    unsafe {
        base.add(offset_of!(AudioBufferList, buffers) + index * size_of::<AudioBuffer>())
            .cast()
    }
}

unsafe fn interleaved<'a>(list: *mut AudioBufferList, frames: u32) -> Option<&'a mut [f32]> {
    if unsafe { (*list).number_buffers } != 1 {
        return None;
    }
    let buffer = unsafe { &mut *buffer_at(list, 0) };
    let samples = frames as usize * CHANNELS as usize;
    let bytes = samples * size_of::<f32>();
    if buffer.number_channels != CHANNELS
        || buffer.data.is_null()
        || (buffer.data_byte_size as usize) < bytes
    {
        return None;
    }
    Some(unsafe { std::slice::from_raw_parts_mut(buffer.data.cast::<f32>(), samples) })
}

unsafe fn silence(list: *mut AudioBufferList) {
    let buffers = unsafe { (*list).number_buffers }.min(MAX_BUFFERS);
    for at in 0..buffers as usize {
        let buffer = unsafe { &mut *buffer_at(list, at) };
        if buffer.data.is_null() {
            continue;
        }
        unsafe { ptr::write_bytes(buffer.data.cast::<u8>(), 0, buffer.data_byte_size as usize) };
    }
}
