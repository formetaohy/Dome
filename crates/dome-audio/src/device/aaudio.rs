use crate::device::{Ending, OutputFormat, Render, Unavailable};
use std::ffi::c_void;
use std::ptr;
use std::sync::atomic::{AtomicBool, Ordering};

const DIRECTION_OUTPUT: i32 = 0;
const SHARING_SHARED: i32 = 1;
const FORMAT_PCM_FLOAT: i32 = 2;
const PERFORMANCE_LOW_LATENCY: i32 = 12;
const CHANNELS: i32 = 2;
const ERROR_TIMEOUT: i32 = -885;
const FRAMES: usize = 512;
const TIMEOUT_NANOS: i64 = 1_000_000_000;

#[link(name = "aaudio")]
unsafe extern "C" {
    fn AAudio_createStreamBuilder(builder: *mut *mut c_void) -> i32;
    fn AAudioStreamBuilder_setDirection(builder: *mut c_void, direction: i32);
    fn AAudioStreamBuilder_setSharingMode(builder: *mut c_void, sharing: i32);
    fn AAudioStreamBuilder_setFormat(builder: *mut c_void, format: i32);
    fn AAudioStreamBuilder_setChannelCount(builder: *mut c_void, channels: i32);
    fn AAudioStreamBuilder_setPerformanceMode(builder: *mut c_void, mode: i32);
    fn AAudioStreamBuilder_openStream(builder: *mut c_void, stream: *mut *mut c_void) -> i32;
    fn AAudioStreamBuilder_delete(builder: *mut c_void) -> i32;
    fn AAudioStream_getSampleRate(stream: *mut c_void) -> i32;
    fn AAudioStream_getChannelCount(stream: *mut c_void) -> i32;
    fn AAudioStream_requestStart(stream: *mut c_void) -> i32;
    fn AAudioStream_requestStop(stream: *mut c_void) -> i32;
    fn AAudioStream_write(
        stream: *mut c_void,
        buffer: *const c_void,
        frames: i32,
        timeout_nanos: i64,
    ) -> i32;
    fn AAudioStream_close(stream: *mut c_void) -> i32;
}

pub struct Session {
    stream: *mut c_void,
    format: OutputFormat,
}

impl Session {
    pub fn open() -> Result<Self, Unavailable> {
        let (stream, format) = open_stream()?;
        Ok(Self { stream, format })
    }

    pub fn format(&self) -> OutputFormat {
        self.format
    }

    fn restart(&mut self) -> Result<(), Unavailable> {
        let stale = std::mem::replace(&mut self.stream, ptr::null_mut());
        if !stale.is_null() {
            let _ = unsafe { AAudioStream_close(stale) };
        }
        let (stream, format) = open_stream()?;
        if format != self.format {
            let _ = unsafe { AAudioStream_close(stream) };
            return Err(Unavailable::new(format!(
                "the AAudio output stream renegotiates {} hertz where the stream it replaces carries {} hertz",
                format.sample_rate(),
                self.format.sample_rate(),
            )));
        }
        self.stream = stream;
        let started = unsafe { AAudioStream_requestStart(self.stream) };
        if started != 0 {
            return Err(Unavailable::new(format!(
                "the AAudio output stream restarts: {started}",
            )));
        }
        Ok(())
    }

    pub fn play(mut self, render: &mut Render, stop: &AtomicBool, ready: &dyn Fn()) -> Ending {
        let started = unsafe { AAudioStream_requestStart(self.stream) };
        if started != 0 {
            return Ending::Device(Unavailable::new(format!(
                "the AAudio output stream starts: {started}",
            )));
        }
        ready();
        let mut block = vec![0.0f32; FRAMES * 2];
        let mut ending = Ending::Stopped;
        let mut recovered = false;
        'playing: while !stop.load(Ordering::Acquire) {
            if !render.mix(&mut block) {
                ending = Ending::Callback(render.reason());
                break;
            }
            let mut offset = 0usize;
            while offset < FRAMES {
                let remaining = (FRAMES - offset) as i32;
                let written = unsafe {
                    AAudioStream_write(
                        self.stream,
                        block.as_ptr().add(offset * 2).cast(),
                        remaining,
                        TIMEOUT_NANOS,
                    )
                };
                if written == ERROR_TIMEOUT {
                    if stop.load(Ordering::Acquire) {
                        break 'playing;
                    }
                    continue;
                }
                if written < 0 {
                    if recovered {
                        ending = Ending::Device(Unavailable::new(format!(
                            "the AAudio output stream writes {remaining} frames: {written} and recovers",
                        )));
                        break 'playing;
                    }
                    recovered = true;
                    match self.restart() {
                        Ok(()) => continue,
                        Err(error) => {
                            ending = Ending::Device(Unavailable::new(format!(
                                "the AAudio output stream writes {remaining} frames: {written} and recovers: {}",
                                error.message(),
                            )));
                            break 'playing;
                        }
                    }
                }
                if written == 0 {
                    ending = Ending::Device(Unavailable::new(
                        "the AAudio output stream accepts no frame of its block",
                    ));
                    break 'playing;
                }
                recovered = false;
                offset += written as usize;
            }
        }
        if !self.stream.is_null() {
            let _ = unsafe { AAudioStream_requestStop(self.stream) };
        }
        ending
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        if !self.stream.is_null() {
            let _ = unsafe { AAudioStream_requestStop(self.stream) };
            let _ = unsafe { AAudioStream_close(self.stream) };
        }
    }
}

fn open_stream() -> Result<(*mut c_void, OutputFormat), Unavailable> {
    let mut builder: *mut c_void = ptr::null_mut();
    let created = unsafe { AAudio_createStreamBuilder(&mut builder) };
    if created != 0 || builder.is_null() {
        return Err(Unavailable::new(format!(
            "the AAudio stream builder opens: {created}",
        )));
    }
    unsafe {
        AAudioStreamBuilder_setDirection(builder, DIRECTION_OUTPUT);
        AAudioStreamBuilder_setSharingMode(builder, SHARING_SHARED);
        AAudioStreamBuilder_setFormat(builder, FORMAT_PCM_FLOAT);
        AAudioStreamBuilder_setChannelCount(builder, CHANNELS);
        AAudioStreamBuilder_setPerformanceMode(builder, PERFORMANCE_LOW_LATENCY);
    }
    let mut stream: *mut c_void = ptr::null_mut();
    let opened = unsafe { AAudioStreamBuilder_openStream(builder, &mut stream) };
    unsafe { AAudioStreamBuilder_delete(builder) };
    if opened != 0 || stream.is_null() {
        return Err(Unavailable::new(format!(
            "the AAudio output stream opens: {opened}",
        )));
    }
    let rate = unsafe { AAudioStream_getSampleRate(stream) };
    let channels = unsafe { AAudioStream_getChannelCount(stream) };
    if rate <= 0 || channels != CHANNELS {
        unsafe { AAudioStream_close(stream) };
        return Err(Unavailable::new(format!(
            "the AAudio output stream plays {channels} channels at {rate} hertz",
        )));
    }
    Ok((stream, OutputFormat::new(rate as u32, 2)))
}
