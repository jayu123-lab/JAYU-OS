//! What the speakers play, as the music visualizers need it: the loudness,
//! the spectrum in bands (low to high) and the waveform, plus a beat that
//! jumps on each kick. Read from the default output through WASAPI
//! loopback (what Windows mixes for the speakers, nothing recorded), on a
//! thread that only runs while a visualizer is on and music plays.

use std::{
    f32::consts::PI,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::Duration,
};

use windows::Win32::{
    Media::Audio::{
        AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_LOOPBACK, IAudioCaptureClient, IAudioClient,
        eConsole, eRender,
    },
    System::Com::{CLSCTX_ALL, CoTaskMemFree},
};

/// Bands in [`Frame::bands`].
pub const BANDS: usize = 48;
/// Points in [`Frame::wave`].
pub const WAVE: usize = 128;
/// Samples each analysis looks at (a power of two).
const WINDOW: usize = 1024;

/// One look at the sound.
#[derive(Clone, Copy, Debug)]
pub struct Frame {
    /// Loudness, 0–1, smoothed.
    pub level: f32,
    /// The spectrum, low to high on a logarithmic scale, each 0–1:
    /// quick to rise, slower to fall, as a meter.
    pub bands: [f32; BANDS],
    /// The waveform of the latest moment, −1–1.
    pub wave: [f32; WAVE],
    /// Jumps to 1 on a beat (a kick in the low end) and falls away.
    pub beat: f32,
}

impl Default for Frame {
    fn default() -> Self {
        Self {
            level: 0.0,
            bands: [0.0; BANDS],
            wave: [0.0; WAVE],
            beat: 0.0,
        }
    }
}

/// The running analysis; stops when dropped.
pub struct Spectrum {
    frame: Arc<Mutex<Frame>>,
    stop: Arc<AtomicBool>,
}

impl Spectrum {
    #[must_use]
    pub fn start() -> Self {
        let frame = Arc::new(Mutex::new(Frame::default()));
        let stop = Arc::new(AtomicBool::new(false));
        {
            let (frame, stop) = (frame.clone(), stop.clone());
            let _ = thread::Builder::new()
                .name("norbanner-spectrum".into())
                .spawn(move || {
                    let _ = listen(&frame, &stop);
                });
        }
        Self { frame, stop }
    }

    /// The latest look at the sound.
    #[must_use]
    pub fn frame(&self) -> Frame {
        self.frame.lock().map(|f| *f).unwrap_or_default()
    }
}

impl Drop for Spectrum {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// In-place radix-2 FFT of `re`/`im` (length a power of two).
fn fft(re: &mut [f32], im: &mut [f32]) {
    let n = re.len();
    let mut j = 0;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j |= bit;
        if i < j {
            re.swap(i, j);
            im.swap(i, j);
        }
    }
    let mut len = 2;
    while len <= n {
        let angle = -2.0 * PI / len as f32;
        let (w_im, w_re) = angle.sin_cos();
        for start in (0..n).step_by(len) {
            let (mut c_re, mut c_im) = (1.0_f32, 0.0_f32);
            for k in 0..len / 2 {
                let (a, b) = (start + k, start + k + len / 2);
                let t_re = re[b] * c_re - im[b] * c_im;
                let t_im = re[b] * c_im + im[b] * c_re;
                re[b] = re[a] - t_re;
                im[b] = im[a] - t_im;
                re[a] += t_re;
                im[a] += t_im;
                let next = c_re * w_re - c_im * w_im;
                c_im = c_re * w_im + c_im * w_re;
                c_re = next;
            }
        }
        len <<= 1;
    }
}

/// What the analysis keeps between looks.
struct Analysis {
    rate: f32,
    window: [f32; WINDOW],
    /// The latest samples, oldest first.
    samples: Vec<f32>,
    frame: Frame,
    /// The low end's recent average, for the beat.
    bass_average: f32,
}

impl Analysis {
    fn new(rate: f32) -> Self {
        let mut window = [0.0; WINDOW];
        for (i, w) in window.iter_mut().enumerate() {
            *w = 0.5 - 0.5 * (2.0 * PI * i as f32 / (WINDOW - 1) as f32).cos();
        }
        Self {
            rate,
            window,
            samples: vec![0.0; WINDOW],
            frame: Frame::default(),
            bass_average: 0.0,
        }
    }

    fn push(&mut self, mono: &[f32]) {
        self.samples.extend_from_slice(mono);
        let extra = self.samples.len().saturating_sub(WINDOW);
        self.samples.drain(..extra);
    }

    /// Looks at the latest window; `heard` false fades everything out.
    fn look(&mut self, heard: bool) -> Frame {
        let f = &mut self.frame;
        if !heard {
            f.level *= 0.85;
            f.beat *= 0.85;
            for b in &mut f.bands {
                *b *= 0.85;
            }
            for w in &mut f.wave {
                *w *= 0.8;
            }
            return *f;
        }
        let latest = &self.samples[self.samples.len() - WINDOW..];
        // Loudness.
        let rms = (latest.iter().map(|s| s * s).sum::<f32>() / WINDOW as f32).sqrt();
        let level = (rms * 3.2).min(1.0);
        f.level = if level > f.level {
            level
        } else {
            f.level * 0.9 + level * 0.1
        };
        // The waveform: the latest moment, evenly picked.
        let step = WINDOW / WAVE;
        for (i, w) in f.wave.iter_mut().enumerate() {
            *w = latest[i * step].clamp(-1.0, 1.0);
        }
        // The spectrum.
        let mut re: Vec<f32> = latest
            .iter()
            .zip(&self.window)
            .map(|(s, w)| s * w)
            .collect();
        let mut im = vec![0.0; WINDOW];
        fft(&mut re, &mut im);
        let bin_hz = self.rate / WINDOW as f32;
        let (low, high) = (40.0_f32, 16_000.0_f32.min(self.rate / 2.0));
        let mut bass = 0.0;
        for (k, band) in f.bands.iter_mut().enumerate() {
            let from = low * (high / low).powf(k as f32 / BANDS as f32);
            let to = low * (high / low).powf((k + 1) as f32 / BANDS as f32);
            let first = ((from / bin_hz) as usize).max(1);
            let last = ((to / bin_hz) as usize).max(first + 1).min(WINDOW / 2);
            let mut energy = 0.0_f32;
            for i in first..last {
                energy = energy.max((re[i] * re[i] + im[i] * im[i]).sqrt());
            }
            // To decibels, then 0–1 over a 60 dB range.
            let db = 20.0 * (energy / (WINDOW as f32 / 4.0)).max(1e-6).log10();
            let value = ((db + 62.0) / 58.0).clamp(0.0, 1.0);
            *band = if value > *band {
                *band * 0.3 + value * 0.7
            } else {
                *band * 0.82 + value * 0.18
            };
            if to <= 150.0 {
                bass += value;
            }
        }
        // A beat: the low end jumping well above its recent average.
        if bass > self.bass_average * 1.35 && bass > 0.6 && f.beat < 0.5 {
            f.beat = 1.0;
        } else {
            f.beat *= 0.86;
        }
        self.bass_average = self.bass_average * 0.92 + bass * 0.08;
        *f
    }
}

/// Listens to the default output until `stop`, keeping the latest frame.
fn listen(frame: &Mutex<Frame>, stop: &AtomicBool) -> Option<()> {
    let enumerator = crate::audio_devices::device_enumerator()?;
    // SAFETY: Shared-mode loopback capture on objects created here; each
    // packet is read within its GetBuffer/ReleaseBuffer pair and its length
    // comes from Windows; the mix format is freed once read.
    unsafe {
        let device = enumerator.GetDefaultAudioEndpoint(eRender, eConsole).ok()?;
        let client: IAudioClient = device.Activate(CLSCTX_ALL, None).ok()?;
        let format = client.GetMixFormat().ok()?;
        let sample = crate::audio_devices::sample_of(&*format);
        let channels = usize::from((*format).nChannels.max(1));
        let rate = (*format).nSamplesPerSec as f32;
        let initialized = client.Initialize(
            AUDCLNT_SHAREMODE_SHARED,
            AUDCLNT_STREAMFLAGS_LOOPBACK,
            1_000_000, // 100 ms, in 100 ns units.
            0,
            format,
            None,
        );
        CoTaskMemFree(Some(format as *const std::ffi::c_void));
        initialized.ok()?;
        let capture: IAudioCaptureClient = client.GetService().ok()?;
        client.Start().ok()?;
        let mut analysis = Analysis::new(rate.max(8000.0));
        let mut mono = Vec::new();
        while !stop.load(Ordering::Relaxed) {
            thread::sleep(Duration::from_millis(30));
            let mut heard = false;
            loop {
                let packet = capture.GetNextPacketSize().unwrap_or(0);
                if packet == 0 {
                    break;
                }
                let mut data = std::ptr::null_mut();
                let mut frames = 0u32;
                let mut flags = 0u32;
                if capture
                    .GetBuffer(&raw mut data, &raw mut frames, &raw mut flags, None, None)
                    .is_err()
                {
                    break;
                }
                // AUDCLNT_BUFFERFLAGS_SILENT: the data is to be read as silence.
                if flags & 0x2 == 0 && !data.is_null() {
                    mono.clear();
                    let count = frames as usize * channels;
                    crate::audio_devices::mix_down(sample, data, count, channels, &mut mono);
                    analysis.push(&mono);
                    heard = true;
                }
                let _ = capture.ReleaseBuffer(frames);
            }
            let look = analysis.look(heard);
            if let Ok(mut shared) = frame.lock() {
                *shared = look;
            }
        }
        let _ = client.Stop();
    }
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tone_lights_its_band() {
        let rate = 48_000.0;
        let mut analysis = Analysis::new(rate);
        let tone: Vec<f32> = (0..WINDOW * 2)
            .map(|i| (2.0 * PI * 1000.0 * i as f32 / rate).sin() * 0.5)
            .collect();
        analysis.push(&tone);
        let mut frame = analysis.look(true);
        for _ in 0..6 {
            frame = analysis.look(true);
        }
        let loudest = frame
            .bands
            .iter()
            .enumerate()
            .max_by(|a, b| a.1.total_cmp(b.1))
            .map(|(i, _)| i)
            .unwrap_or(0);
        // 1 kHz sits about 58 % up a 40 Hz – 16 kHz log scale.
        let expected =
            (BANDS as f32 * (1000.0_f32 / 40.0).ln() / (16_000.0_f32 / 40.0).ln()) as usize;
        assert!(loudest.abs_diff(expected) <= 1, "{loudest} vs {expected}");
        assert!(frame.level > 0.5);
    }
}
