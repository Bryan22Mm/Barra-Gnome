//! Visualizador en vivo: analiza el sonido que sale por los altavoces (WASAPI en modo
//! "loopback"; no usa el micrófono). El audio solo se procesa en memoria: no se guarda ni se envía.

use std::f32::consts::PI;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use windows::Win32::Media::Audio::{
    AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_LOOPBACK, IAudioCaptureClient, IAudioClient,
    IMMDeviceEnumerator, MMDeviceEnumerator, eConsole, eRender,
};
use windows::Win32::System::Com::{CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree};

pub const BANDS: usize = 48;
const SIZE: usize = 2048;
const FPS: u64 = 25;

pub struct Spectrum {
    on: Arc<AtomicBool>,
    levels: Arc<Mutex<[f32; BANDS]>>,
    started: bool,
}

impl Spectrum {
    pub fn new() -> Self {
        Spectrum { on: Arc::new(AtomicBool::new(false)), levels: Arc::new(Mutex::new([0.0; BANDS])), started: false }
    }

    /// Solo trabaja cuando hay algo que dibujar.
    pub fn set_active(&mut self, on: bool) {
        self.on.store(on, Ordering::SeqCst);
        if on && !self.started {
            self.started = true;
            let (flag, out) = (self.on.clone(), self.levels.clone());
            crate::spawn("visualizador", move || run(flag, out));
        }
        if !on {
            *self.levels.lock().unwrap() = [0.0; BANDS];
        }
    }

    pub fn active(&self) -> bool {
        self.on.load(Ordering::SeqCst)
    }

    /// Niveles de 0 a 1, de graves a agudos.
    pub fn levels(&self) -> [f32; BANDS] {
        *self.levels.lock().unwrap()
    }
}

fn run(on: Arc<AtomicBool>, out: Arc<Mutex<[f32; BANDS]>>) {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
    loop {
        while !on.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(200));
        }
        // se vuelve a abrir cada vez: así se detecta si cambió la salida de sonido
        if listen(&on, &out).is_err() {
            std::thread::sleep(Duration::from_secs(3));
        }
        if !on.load(Ordering::SeqCst) {
            *out.lock().unwrap() = [0.0; BANDS];
        }
    }
}

fn listen(on: &AtomicBool, out: &Mutex<[f32; BANDS]>) -> windows::core::Result<()> {
    unsafe {
        let en: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let dev = en.GetDefaultAudioEndpoint(eRender, eConsole)?;
        let client: IAudioClient = dev.Activate(CLSCTX_ALL, None)?;
        let fmt = client.GetMixFormat()?;
        let (channels, rate, bits) = ((*fmt).nChannels as usize, (*fmt).nSamplesPerSec as f32, (*fmt).wBitsPerSample);
        let init = client.Initialize(AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_LOOPBACK, 10_000_000, 0, fmt, None);
        CoTaskMemFree(Some(fmt as *const _));
        init?;
        if bits != 32 || channels == 0 {
            return Err(windows::core::Error::empty()); // el modo compartido siempre da float de 32 bits
        }
        let capture: IAudioCaptureClient = client.GetService()?;
        client.Start()?;

        let mut buf = vec![0f32; SIZE];
        let mut smooth = [0f32; BANDS];
        let window: Vec<f32> = (0..SIZE).map(|i| 0.5 - 0.5 * (2.0 * PI * i as f32 / (SIZE - 1) as f32).cos()).collect();
        let edges: Vec<f32> = (0..=BANDS).map(|i| 45.0 * (14000.0f32 / 45.0).powf(i as f32 / BANDS as f32) * SIZE as f32 / rate).collect();
        let lo: Vec<usize> = edges[..BANDS].iter().map(|e| *e as usize).collect();
        let hi: Vec<usize> = (0..BANDS).map(|i| (edges[i + 1] as usize).max(lo[i] + 1)).collect();
        let mut last = Instant::now();
        let mut result = Ok(());
        while on.load(Ordering::SeqCst) {
            let mut got = false;
            loop {
                let n = capture.GetNextPacketSize()?;
                if n == 0 {
                    break;
                }
                let mut data = std::ptr::null_mut();
                let mut frames = 0u32;
                let mut flags = 0u32;
                capture.GetBuffer(&mut data, &mut frames, &mut flags, None, None)?;
                let samples = std::slice::from_raw_parts(data as *const f32, frames as usize * channels);
                let silent = flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0;
                let mono: Vec<f32> = samples.chunks(channels)
                    .map(|c| if silent { 0.0 } else { c.iter().sum::<f32>() / channels as f32 }).collect();
                capture.ReleaseBuffer(frames)?;
                let take = mono.len().min(SIZE);
                buf.drain(..take);
                buf.extend_from_slice(&mono[mono.len() - take..]);
                got = true;
            }
            let mut target = [0f32; BANDS];
            if got {
                last = Instant::now();
                let mag = spectrum(&buf, &window);
                for i in 0..BANDS {
                    let peak = mag[lo[i].min(mag.len() - 1)..hi[i].min(mag.len())].iter().cloned().fold(0.0, f32::max);
                    let tilt = 16.0 * i as f32 / (BANDS - 1) as f32; // los agudos suenan más bajo: se compensan un poco
                    let db = 20.0 * (peak + 1e-6).log10() + tilt;
                    target[i] = ((db + 58.0) / 52.0).clamp(0.0, 1.0);
                }
            } else if last.elapsed() > Duration::from_secs(3) {
                break; // sin sonido: quizá se cambió a otros altavoces o auriculares
            }
            for i in 0..BANDS {
                smooth[i] = target[i].max(smooth[i] * 0.82);
            }
            *out.lock().unwrap() = smooth;
            std::thread::sleep(Duration::from_millis(1000 / FPS));
        }
        if let Err(e) = client.Stop() {
            result = Err(e);
        }
        result
    }
}

/// Magnitudes de la FFT (radix 2), normalizadas como en la versión de Python.
fn spectrum(buf: &[f32], window: &[f32]) -> Vec<f32> {
    let n = buf.len();
    let mut re: Vec<f32> = buf.iter().zip(window).map(|(s, w)| s * w).collect();
    let mut im = vec![0f32; n];
    let bits = n.trailing_zeros();
    for i in 0..n {
        let j = i.reverse_bits() >> (usize::BITS - bits);
        if j > i {
            re.swap(i, j);
        }
    }
    let mut len = 2;
    while len <= n {
        let ang = -2.0 * PI / len as f32;
        for start in (0..n).step_by(len) {
            for k in 0..len / 2 {
                let (s, c) = (ang * k as f32).sin_cos();
                let (a, b) = (start + k, start + k + len / 2);
                let tr = re[b] * c - im[b] * s;
                let ti = re[b] * s + im[b] * c;
                re[b] = re[a] - tr;
                im[b] = im[a] - ti;
                re[a] += tr;
                im[a] += ti;
            }
        }
        len <<= 1;
    }
    (0..=n / 2).map(|i| (re[i] * re[i] + im[i] * im[i]).sqrt() / (n as f32 / 4.0)).collect()
}
