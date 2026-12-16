use crate::device::{Ending, OutputFormat, Render, Unavailable};
use std::ffi::c_void;
use std::mem::{offset_of, size_of};
use std::ptr;
use std::sync::atomic::{AtomicBool, Ordering};
use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0, WAIT_TIMEOUT};
use windows::Win32::Media::Audio::{
    AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_EVENTCALLBACK, IAudioClient, IAudioRenderClient,
    IMMDeviceEnumerator, MMDeviceEnumerator, WAVEFORMATEX, WAVEFORMATEXTENSIBLE, eConsole, eRender,
};
use windows::Win32::Media::KernelStreaming::{KSDATAFORMAT_SUBTYPE_PCM, WAVE_FORMAT_EXTENSIBLE};
use windows::Win32::Media::Multimedia::{KSDATAFORMAT_SUBTYPE_IEEE_FLOAT, WAVE_FORMAT_IEEE_FLOAT};
use windows::Win32::System::Com::{
    CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree,
    CoUninitialize,
};
use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};
use windows::core::IUnknown;

const WAIT_MILLISECONDS: u32 = 20;
const STREAM_BUFFERING: i64 = 0;
const CHANNEL_TAG_PCM: u16 = 1;
const SPEAKER_FRONT_LEFT: u32 = 0x1;
const SPEAKER_FRONT_RIGHT: u32 = 0x2;

struct Com;

impl Com {
    fn new() -> Result<Self, Unavailable> {
        let result = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        if result.is_err() {
            return Err(Unavailable::new(format!(
                "the audio thread joins a COM apartment: {result:?}",
            )));
        }
        Ok(Self)
    }
}

impl Drop for Com {
    fn drop(&mut self) {
        unsafe { CoUninitialize() };
    }
}

struct MixFormat(*mut WAVEFORMATEX);

impl MixFormat {
    fn open(client: &IAudioClient) -> Result<Self, Unavailable> {
        let format = unsafe { client.GetMixFormat() }.map_err(|error| {
            Unavailable::new(format!("the audio endpoint names no mix format: {error}"))
        })?;
        Ok(Self(format))
    }

    fn fields(&self) -> (u16, u16, u32, u16, u16, u16) {
        let format = unsafe { ptr::read_unaligned(self.0) };
        (
            format.wFormatTag,
            format.nChannels,
            format.nSamplesPerSec,
            format.wBitsPerSample,
            format.nBlockAlign,
            format.cbSize,
        )
    }

    fn subformat(&self, extra: u16) -> windows::core::GUID {
        let needed = size_of::<WAVEFORMATEXTENSIBLE>() - size_of::<WAVEFORMATEX>();
        if usize::from(extra) < needed {
            return windows::core::GUID::zeroed();
        }
        let held = unsafe { ptr::read_unaligned(self.0.cast::<WAVEFORMATEXTENSIBLE>()) };
        held.SubFormat
    }

    fn channel_mask(&self, extra: u16) -> u32 {
        let needed = offset_of!(WAVEFORMATEXTENSIBLE, dwChannelMask) + size_of::<u32>()
            - size_of::<WAVEFORMATEX>();
        if usize::from(extra) < needed {
            return 0;
        }
        let held = unsafe { ptr::read_unaligned(self.0.cast::<WAVEFORMATEXTENSIBLE>()) };
        held.dwChannelMask
    }
}

impl Drop for MixFormat {
    fn drop(&mut self) {
        unsafe { CoTaskMemFree(Some(self.0.cast::<c_void>())) };
    }
}

#[derive(Clone, Copy)]
enum Storage {
    Float32,
    Integer16,
    Integer24,
    Integer32,
}

impl Storage {
    fn bytes(self) -> usize {
        match self {
            Self::Float32 | Self::Integer32 => 4,
            Self::Integer16 => 2,
            Self::Integer24 => 3,
        }
    }
}

struct Event(HANDLE);

impl Event {
    fn new() -> Result<Self, Unavailable> {
        let handle = unsafe { CreateEventW(None, false, false, None) }
            .map_err(|error| Unavailable::new(format!("an audio event opens: {error}")))?;
        Ok(Self(handle))
    }
}

impl Drop for Event {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.0) }.expect("an audio event closes");
    }
}

pub struct Session {
    client: IAudioClient,
    render: IAudioRenderClient,
    event: Event,
    format: OutputFormat,
    storage: Storage,
    device_channels: usize,
    front_left: usize,
    front_right: usize,
    buffer_frames: u32,
    started: bool,
    scratch: Vec<f32>,
    _com: Com,
}

impl Session {
    pub fn open() -> Result<Self, Unavailable> {
        let com = Com::new()?;
        let enumerator = unsafe {
            CoCreateInstance::<_, IMMDeviceEnumerator>(
                &MMDeviceEnumerator,
                None::<&IUnknown>,
                CLSCTX_ALL,
            )
        }
        .map_err(|error| {
            Unavailable::new(format!("the audio endpoint enumerator opens: {error}"))
        })?;
        let endpoint =
            unsafe { enumerator.GetDefaultAudioEndpoint(eRender, eConsole) }.map_err(|error| {
                Unavailable::new(format!("a default audio render endpoint opens: {error}"))
            })?;
        let client: IAudioClient =
            unsafe { endpoint.Activate(CLSCTX_ALL, None) }.map_err(|error| {
                Unavailable::new(format!("the audio client of the endpoint opens: {error}"))
            })?;
        let mix = MixFormat::open(&client)?;
        let (tag, channels, rate, bits, block_align, extra) = mix.fields();
        let subformat = if tag == WAVE_FORMAT_EXTENSIBLE as u16 {
            mix.subformat(extra)
        } else {
            windows::core::GUID::zeroed()
        };
        let storage = storage_of(tag, bits, extra, subformat)?;
        let device_channels = usize::from(channels);
        let mask = if tag == WAVE_FORMAT_EXTENSIBLE as u16 {
            mix.channel_mask(extra)
        } else {
            0
        };
        let (front_left, front_right) = front_channels(device_channels, mask)?;
        if device_channels == 0 || block_align == 0 {
            return Err(Unavailable::new(format!(
                "an audio endpoint of {device_channels} channels and {block_align} bytes belts no frame",
            )));
        }
        if rate == 0 {
            return Err(Unavailable::new(
                "an audio endpoint of no sample rate plays no frame",
            ));
        }
        let frame_bytes = device_channels * storage.bytes();
        if usize::from(block_align) != frame_bytes {
            return Err(Unavailable::new(format!(
                "an audio endpoint belts {block_align} byte frames where {device_channels} channels of {} bit samples belt {frame_bytes}",
                storage.bytes() * 8,
            )));
        }
        let event = Event::new()?;
        unsafe {
            client.Initialize(
                AUDCLNT_SHAREMODE_SHARED,
                AUDCLNT_STREAMFLAGS_EVENTCALLBACK,
                STREAM_BUFFERING,
                STREAM_BUFFERING,
                mix.0,
                None,
            )
        }
        .map_err(|error| Unavailable::new(format!("the audio client starts: {error}")))?;
        unsafe { client.SetEventHandle(event.0) }
            .map_err(|error| Unavailable::new(format!("the audio client waits: {error}")))?;
        let render: IAudioRenderClient = unsafe { client.GetService() }
            .map_err(|error| Unavailable::new(format!("the audio renderer opens: {error}")))?;
        let buffer_frames = unsafe { client.GetBufferSize() }
            .map_err(|error| Unavailable::new(format!("the audio buffer sizes: {error}")))?;
        if buffer_frames == 0 {
            return Err(Unavailable::new(
                "an audio endpoint holds a buffer of no frame",
            ));
        }
        Ok(Self {
            client,
            render,
            event,
            format: OutputFormat::new(rate, 2),
            storage,
            device_channels,
            front_left,
            front_right,
            buffer_frames,
            started: false,
            scratch: vec![0.0; buffer_frames as usize * 2],
            _com: com,
        })
    }

    pub fn format(&self) -> OutputFormat {
        self.format
    }

    pub fn play(mut self, render: &mut Render, stop: &AtomicBool, ready: &dyn Fn()) -> Ending {
        if let Err(error) = unsafe { self.client.Start() } {
            return Ending::Device(Unavailable::new(format!("the audio client plays: {error}")));
        }
        self.started = true;
        ready();
        let mut ending = Ending::Stopped;
        while !stop.load(Ordering::Acquire) {
            let waited = unsafe { WaitForSingleObject(self.event.0, WAIT_MILLISECONDS) };
            if waited == WAIT_TIMEOUT {
                continue;
            }
            if waited != WAIT_OBJECT_0 {
                ending = Ending::Device(Unavailable::new(format!(
                    "the audio event signals {waited:?}",
                )));
                break;
            }
            let padding = match unsafe { self.client.GetCurrentPadding() } {
                Ok(padding) => padding,
                Err(error) => {
                    ending = Ending::Device(Unavailable::new(format!(
                        "the audio client reports its padding: {error}",
                    )));
                    break;
                }
            };
            let available = self.buffer_frames.saturating_sub(padding);
            if available == 0 {
                continue;
            }
            let frames = available as usize;
            let destination = match unsafe { self.render.GetBuffer(available) } {
                Ok(destination) => destination,
                Err(error) => {
                    ending = Ending::Device(Unavailable::new(format!(
                        "the audio renderer takes {available} frames: {error}",
                    )));
                    break;
                }
            };
            if !render.mix(&mut self.scratch[..frames * 2]) {
                self.scratch[..frames * 2].fill(0.0);
                self.write(destination, frames);
                let _ = unsafe { self.render.ReleaseBuffer(available, 0) };
                ending = Ending::Callback(render.reason());
                break;
            }
            self.write(destination, frames);
            if let Err(error) = unsafe { self.render.ReleaseBuffer(available, 0) } {
                ending = Ending::Device(Unavailable::new(format!(
                    "the audio renderer releases {available} frames: {error}",
                )));
                break;
            }
        }
        let _ = unsafe { self.client.Stop() };
        self.started = false;
        ending
    }

    fn channel_value(&self, left: f32, right: f32, channel: usize) -> f32 {
        if self.device_channels == 1 {
            return (left + right) * 0.5;
        }
        if channel == self.front_left {
            left
        } else if channel == self.front_right {
            right
        } else {
            0.0
        }
    }

    fn write(&self, destination: *mut u8, frames: usize) {
        let source = &self.scratch[..frames * 2];
        match self.storage {
            Storage::Float32 => {
                for frame in 0..frames {
                    let left = source[frame * 2];
                    let right = source[frame * 2 + 1];
                    for channel in 0..self.device_channels {
                        let value = self.channel_value(left, right, channel);
                        unsafe {
                            destination
                                .cast::<f32>()
                                .add(frame * self.device_channels + channel)
                                .write(value);
                        }
                    }
                }
            }
            Storage::Integer16 => {
                for frame in 0..frames {
                    let left = source[frame * 2];
                    let right = source[frame * 2 + 1];
                    for channel in 0..self.device_channels {
                        let value = self.channel_value(left, right, channel);
                        let held = (value.clamp(-1.0, 1.0) * f32::from(i16::MAX)) as i16;
                        unsafe {
                            destination
                                .cast::<i16>()
                                .add(frame * self.device_channels + channel)
                                .write(held);
                        }
                    }
                }
            }
            Storage::Integer24 => {
                for frame in 0..frames {
                    let left = source[frame * 2];
                    let right = source[frame * 2 + 1];
                    for channel in 0..self.device_channels {
                        let value = self.channel_value(left, right, channel);
                        let held = (value.clamp(-1.0, 1.0) * 8_388_607.0) as i32;
                        let bytes = held.to_le_bytes();
                        let at = (frame * self.device_channels + channel) * 3;
                        unsafe {
                            ptr::copy_nonoverlapping(bytes.as_ptr(), destination.add(at), 3);
                        }
                    }
                }
            }
            Storage::Integer32 => {
                for frame in 0..frames {
                    let left = source[frame * 2];
                    let right = source[frame * 2 + 1];
                    for channel in 0..self.device_channels {
                        let value = self.channel_value(left, right, channel);
                        let held = (value.clamp(-1.0, 1.0) * 2_147_483_647.0) as i32;
                        unsafe {
                            destination
                                .cast::<i32>()
                                .add(frame * self.device_channels + channel)
                                .write(held);
                        }
                    }
                }
            }
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        if self.started {
            let _ = unsafe { self.client.Stop() };
        }
    }
}

fn front_channels(channels: usize, mask: u32) -> Result<(usize, usize), Unavailable> {
    if channels <= 1 {
        return Ok((0, 0));
    }
    if mask == 0 {
        return Ok((0, 1));
    }
    if mask.count_ones() as usize != channels {
        return Err(Unavailable::new(format!(
            "an audio endpoint belts {channels} channels where its speaker mask {mask:#x} names {} positions",
            mask.count_ones(),
        )));
    }
    if mask & SPEAKER_FRONT_LEFT == 0 || mask & SPEAKER_FRONT_RIGHT == 0 {
        return Err(Unavailable::new(format!(
            "an audio endpoint of {channels} channels belts no front pair under its speaker mask {mask:#x}",
        )));
    }
    let index_of = |speaker: u32| (mask & (speaker - 1)).count_ones() as usize;
    Ok((index_of(SPEAKER_FRONT_LEFT), index_of(SPEAKER_FRONT_RIGHT)))
}

fn storage_of(
    tag: u16,
    bits: u16,
    extra: u16,
    subformat: windows::core::GUID,
) -> Result<Storage, Unavailable> {
    let tag = if tag == WAVE_FORMAT_EXTENSIBLE as u16 {
        if extra < size_of::<WAVEFORMATEXTENSIBLE>() as u16 - size_of::<WAVEFORMATEX>() as u16 {
            return Err(Unavailable::new(format!(
                "an extensible audio format of {extra} extra bytes holds no subformat",
            )));
        }
        if subformat == KSDATAFORMAT_SUBTYPE_IEEE_FLOAT {
            WAVE_FORMAT_IEEE_FLOAT as u16
        } else if subformat == KSDATAFORMAT_SUBTYPE_PCM {
            CHANNEL_TAG_PCM
        } else {
            return Err(Unavailable::new(format!(
                "an audio endpoint mixes the unknown sample format {subformat:?}",
            )));
        }
    } else {
        tag
    };
    let storage = match (tag, bits) {
        (tag, 32) if tag == WAVE_FORMAT_IEEE_FLOAT as u16 => Storage::Float32,
        (CHANNEL_TAG_PCM, 16) => Storage::Integer16,
        (CHANNEL_TAG_PCM, 24) => Storage::Integer24,
        (CHANNEL_TAG_PCM, 32) => Storage::Integer32,
        _ => {
            return Err(Unavailable::new(format!(
                "an audio endpoint mixes {bits} bit samples of format {tag}",
            )));
        }
    };
    Ok(storage)
}
