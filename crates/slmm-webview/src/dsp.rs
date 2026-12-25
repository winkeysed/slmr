//! DSP-цепочка эффектов и анализ спектра/волны для визуализатора.
//! Повторяет порядок Web Audio из прежнего фронтенда: lowshelf → lowpass →
//! peaking → dry/reverb → StereoPanner (8D) → analyser. Всё считается в Rust.

use crate::settings::FxSettings;
use std::f32::consts::PI;

pub const FFT_SIZE: usize = 256;
pub const SPECTRUM_BINS: usize = 128;
pub const WAVEFORM_SAMPLES: usize = 256;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FxParams {
    pub reverb: bool,
    pub reverb_mix: f32,
    pub bass: bool,
    pub bass_gain: f32,
    pub lofi: bool,
    pub pan8d: bool,
}

impl Default for FxParams {
    fn default() -> Self {
        Self::from_settings(&FxSettings::default())
    }
}

impl FxParams {
    pub fn from_settings(fx: &FxSettings) -> Self {
        Self {
            reverb: fx.reverb,
            reverb_mix: fx.reverb_mix.clamp(0.1, 0.8),
            bass: fx.bass,
            bass_gain: fx.bass_gain.clamp(2.0, 12.0),
            lofi: fx.lofi,
            pan8d: fx.pan8d,
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct BiquadCoeffs {
    b0: f32,
    b1: f32,
    b2: f32,
    a1: f32,
    a2: f32,
}

impl BiquadCoeffs {
    fn normalized(b0: f32, b1: f32, b2: f32, a0: f32, a1: f32, a2: f32) -> Self {
        let inv = if a0.abs() < 1e-12 { 0.0 } else { 1.0 / a0 };
        Self {
            b0: b0 * inv,
            b1: b1 * inv,
            b2: b2 * inv,
            a1: a1 * inv,
            a2: a2 * inv,
        }
    }

    fn low_shelf(sample_rate: f32, frequency: f32, gain_db: f32) -> Self {
        let frequency = frequency.clamp(10.0, sample_rate * 0.45);
        let a = 10.0_f32.powf(gain_db / 40.0);
        let w0 = 2.0 * PI * frequency / sample_rate;
        let cos_w0 = w0.cos();
        let sin_w0 = w0.sin();
        let alpha = sin_w0 * (2.0_f32).sqrt() / 2.0;
        let two_sqrt_a_alpha = 2.0 * a.sqrt() * alpha;
        Self::normalized(
            a * ((a + 1.0) - (a - 1.0) * cos_w0 + two_sqrt_a_alpha),
            2.0 * a * ((a - 1.0) - (a + 1.0) * cos_w0),
            a * ((a + 1.0) - (a - 1.0) * cos_w0 - two_sqrt_a_alpha),
            (a + 1.0) + (a - 1.0) * cos_w0 + two_sqrt_a_alpha,
            -2.0 * ((a - 1.0) + (a + 1.0) * cos_w0),
            (a + 1.0) + (a - 1.0) * cos_w0 - two_sqrt_a_alpha,
        )
    }

    fn low_pass(sample_rate: f32, frequency: f32, q: f32) -> Self {
        let frequency = frequency.clamp(10.0, sample_rate * 0.45);
        let w0 = 2.0 * PI * frequency / sample_rate;
        let cos_w0 = w0.cos();
        let alpha = w0.sin() / (2.0 * q.max(0.01));
        Self::normalized(
            (1.0 - cos_w0) / 2.0,
            1.0 - cos_w0,
            (1.0 - cos_w0) / 2.0,
            1.0 + alpha,
            -2.0 * cos_w0,
            1.0 - alpha,
        )
    }

    fn peaking(sample_rate: f32, frequency: f32, q: f32, gain_db: f32) -> Self {
        let frequency = frequency.clamp(10.0, sample_rate * 0.45);
        let a = 10.0_f32.powf(gain_db / 40.0);
        let w0 = 2.0 * PI * frequency / sample_rate;
        let cos_w0 = w0.cos();
        let alpha = w0.sin() / (2.0 * q.max(0.01));
        Self::normalized(
            1.0 + alpha * a,
            -2.0 * cos_w0,
            1.0 - alpha * a,
            1.0 + alpha / a,
            -2.0 * cos_w0,
            1.0 - alpha / a,
        )
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct Biquad {
    coeffs: BiquadCoeffs,
    z1: f32,
    z2: f32,
}

impl Biquad {
    fn set(&mut self, coeffs: BiquadCoeffs) {
        if (self.coeffs.b0 - coeffs.b0).abs() > 1e-7
            || (self.coeffs.b1 - coeffs.b1).abs() > 1e-7
            || (self.coeffs.b2 - coeffs.b2).abs() > 1e-7
            || (self.coeffs.a1 - coeffs.a1).abs() > 1e-7
            || (self.coeffs.a2 - coeffs.a2).abs() > 1e-7
        {
            self.coeffs = coeffs;
        }
    }

    fn process(&mut self, input: f32) -> f32 {
        let output = self.coeffs.b0 * input + self.z1;
        self.z1 = self.coeffs.b1 * input - self.coeffs.a1 * output + self.z2;
        self.z2 = self.coeffs.b2 * input - self.coeffs.a2 * output;
        output
    }

    fn reset(&mut self) {
        self.z1 = 0.0;
        self.z2 = 0.0;
    }
}

#[derive(Clone, Copy, Debug)]
struct StereoBiquad {
    left: Biquad,
    right: Biquad,
}

impl Default for StereoBiquad {
    fn default() -> Self {
        Self {
            left: Biquad::default(),
            right: Biquad::default(),
        }
    }
}

impl StereoBiquad {
    fn set(&mut self, coeffs: BiquadCoeffs) {
        self.left.set(coeffs);
        self.right.set(coeffs);
    }

    fn process(&mut self, left: f32, right: f32) -> (f32, f32) {
        (self.left.process(left), self.right.process(right))
    }
}

#[derive(Clone, Debug)]
struct CombFilter {
    buffer: Vec<f32>,
    index: usize,
    feedback: f32,
    damp: f32,
    filter_state: f32,
}

impl CombFilter {
    fn new(delay_samples: usize, feedback: f32) -> Self {
        Self {
            buffer: vec![0.0; delay_samples.max(1)],
            index: 0,
            feedback,
            damp: 0.2,
            filter_state: 0.0,
        }
    }

    fn process(&mut self, input: f32) -> f32 {
        let output = self.buffer[self.index];
        self.filter_state = output * (1.0 - self.damp) + self.filter_state * self.damp;
        self.buffer[self.index] = input + self.filter_state * self.feedback;
        self.index += 1;
        if self.index >= self.buffer.len() {
            self.index = 0;
        }
        output
    }
}

#[derive(Clone, Debug)]
struct AllpassFilter {
    buffer: Vec<f32>,
    index: usize,
}

impl AllpassFilter {
    fn new(delay_samples: usize) -> Self {
        Self {
            buffer: vec![0.0; delay_samples.max(1)],
            index: 0,
        }
    }

    fn process(&mut self, input: f32) -> f32 {
        let delayed = self.buffer[self.index];
        let output = -input + delayed;
        self.buffer[self.index] = input + delayed * 0.5;
        self.index += 1;
        if self.index >= self.buffer.len() {
            self.index = 0;
        }
        output
    }
}

#[derive(Clone, Debug)]
struct ReverbChannel {
    combs: Vec<CombFilter>,
    allpasses: Vec<AllpassFilter>,
}

impl ReverbChannel {
    fn new(sample_rate: f32, offsets: &[f32; 4], allpass_ms: [f32; 2]) -> Self {
        let rt60 = 1.35;
        let combs = offsets
            .iter()
            .map(|&ms| {
                let delay_seconds = ms / 1000.0;
                let feedback = 10.0_f32.powf(-3.0 * delay_seconds / rt60).clamp(0.0, 0.95);
                let samples = (delay_seconds * sample_rate).round() as usize;
                CombFilter::new(samples, feedback)
            })
            .collect();
        let allpasses = allpass_ms
            .iter()
            .map(|&ms| AllpassFilter::new((ms / 1000.0 * sample_rate).round() as usize))
            .collect();
        Self { combs, allpasses }
    }

    fn process(&mut self, input: f32) -> f32 {
        let mut output = 0.0;
        for comb in &mut self.combs {
            output += comb.process(input);
        }
        output *= 0.25;
        for allpass in &mut self.allpasses {
            output = allpass.process(output);
        }
        output
    }
}

#[derive(Clone, Debug)]
struct Reverb {
    left: ReverbChannel,
    right: ReverbChannel,
}

impl Reverb {
    fn new(sample_rate: f32) -> Self {
        Self {
            left: ReverbChannel::new(
                sample_rate,
                &[29.7, 37.1, 41.1, 43.7],
                [5.0, 1.7],
            ),
            right: ReverbChannel::new(
                sample_rate,
                &[30.3, 37.9, 41.9, 44.5],
                [5.3, 1.9],
            ),
        }
    }

    fn process(&mut self, left: f32, right: f32) -> (f32, f32) {
        (self.left.process(left), self.right.process(right))
    }
}

pub struct DspChain {
    sample_rate: f32,
    bass: StereoBiquad,
    lofi: StereoBiquad,
    warmth: StereoBiquad,
    reverb: Reverb,
    bass_gain_db: f32,
    lofi_cutoff: f32,
    lofi_warmth_db: f32,
    dry_gain: f32,
    wet_gain: f32,
    pan_depth: f32,
    pan_phase: f32,
}

impl DspChain {
    pub fn new(sample_rate: u32) -> Self {
        let sample_rate = sample_rate.max(1) as f32;
        let mut chain = Self {
            sample_rate,
            bass: StereoBiquad::default(),
            lofi: StereoBiquad::default(),
            warmth: StereoBiquad::default(),
            reverb: Reverb::new(sample_rate),
            bass_gain_db: 0.0,
            lofi_cutoff: 22_000.0,
            lofi_warmth_db: 0.0,
            dry_gain: 1.0,
            wet_gain: 0.0,
            pan_depth: 0.0,
            pan_phase: 0.0,
        };
        chain.rebuild_filters();
        chain
    }

    /// Обновляет сглаженные параметры на блок из `frames` кадров. Коэффициенты
    /// сглаживания соответствуют `setTargetAtTime` из Web Audio.
    pub fn update(&mut self, target: FxParams, frames: usize) {
        let dt = frames as f32 / self.sample_rate;
        let approach = |tau: f32| -> f32 {
            if tau <= 0.0 {
                1.0
            } else {
                1.0 - (-dt / tau).exp()
            }
        };
        let bass_target = if target.bass { target.bass_gain } else { 0.0 };
        let cutoff_target = if target.lofi { 3600.0 } else { 22_000.0 };
        let warmth_target = if target.lofi { 3.5 } else { 0.0 };
        let dry_target = if target.reverb {
            1.0 - target.reverb_mix * 0.20
        } else {
            1.0
        };
        let wet_target = if target.reverb { target.reverb_mix * 0.55 } else { 0.0 };
        let pan_target = if target.pan8d { 0.72 } else { 0.0 };

        self.bass_gain_db += (bass_target - self.bass_gain_db) * approach(0.03);
        self.lofi_cutoff += (cutoff_target - self.lofi_cutoff) * approach(0.04);
        self.lofi_warmth_db += (warmth_target - self.lofi_warmth_db) * approach(0.04);
        self.dry_gain += (dry_target - self.dry_gain) * approach(0.04);
        self.wet_gain += (wet_target - self.wet_gain) * approach(0.04);
        self.pan_depth += (pan_target - self.pan_depth) * approach(0.08);

        self.rebuild_filters();
    }

    fn rebuild_filters(&mut self) {
        self.bass
            .set(BiquadCoeffs::low_shelf(self.sample_rate, 85.0, self.bass_gain_db));
        self.lofi.set(BiquadCoeffs::low_pass(
            self.sample_rate,
            self.lofi_cutoff,
            0.7,
        ));
        self.warmth.set(BiquadCoeffs::peaking(
            self.sample_rate,
            900.0,
            0.85,
            self.lofi_warmth_db,
        ));
    }

    pub fn process_frame(&mut self, left: f32, right: f32) -> (f32, f32) {
        let (left, right) = self.bass.process(left, right);
        let (left, right) = self.lofi.process(left, right);
        let (left, right) = self.warmth.process(left, right);

        let (mut out_left, mut out_right) = if self.wet_gain.abs() > 1e-5 {
            let (wet_left, wet_right) = self.reverb.process(left, right);
            (
                left * self.dry_gain + wet_left * self.wet_gain,
                right * self.dry_gain + wet_right * self.wet_gain,
            )
        } else {
            (left * self.dry_gain, right * self.dry_gain)
        };

        if self.pan_depth.abs() > 1e-4 {
            let pan = self.pan_phase.sin() * self.pan_depth;
            if pan > 0.0 {
                out_left *= (pan * PI / 2.0).cos();
            } else if pan < 0.0 {
                out_right *= (-pan * PI / 2.0).cos();
            }
            self.pan_phase += 2.0 * PI * 0.18 / self.sample_rate;
            if self.pan_phase >= 2.0 * PI {
                self.pan_phase -= 2.0 * PI;
            }
        }

        (sanitize(out_left), sanitize(out_right))
    }
}

fn sanitize(value: f32) -> f32 {
    if value.is_finite() {
        value.clamp(-4.0, 4.0)
    } else {
        0.0
    }
}

#[derive(Clone, Debug)]
pub struct VisualizerBuffer {
    samples: Vec<f32>,
    write: usize,
    len: usize,
}

impl VisualizerBuffer {
    pub fn new() -> Self {
        Self {
            samples: vec![0.0; WAVEFORM_SAMPLES * 4],
            write: 0,
            len: 0,
        }
    }

    pub fn clear(&mut self) {
        self.samples.fill(0.0);
        self.write = 0;
        self.len = 0;
    }

    pub fn push(&mut self, input: &[f32]) {
        let capacity = self.samples.len();
        for &sample in input {
            self.samples[self.write] = if sample.is_finite() { sample } else { 0.0 };
            self.write = (self.write + 1) % capacity;
            self.len = (self.len + 1).min(capacity);
        }
    }

    pub fn latest(&self) -> [f32; WAVEFORM_SAMPLES] {
        let mut output = [0.0; WAVEFORM_SAMPLES];
        let available = self.len.min(WAVEFORM_SAMPLES);
        let capacity = self.samples.len();
        let start_write = (self.write + capacity - available) % capacity;
        let offset = WAVEFORM_SAMPLES - available;
        for index in 0..available {
            output[offset + index] = self.samples[(start_write + index) % capacity];
        }
        output
    }
}

impl Default for VisualizerBuffer {
    fn default() -> Self {
        Self::new()
    }
}

/// Радикс-2 FFT на 256 точек: без сторонних крейтов и `unsafe`.
fn fft_256(input: &[f32; FFT_SIZE]) -> [(f32, f32); FFT_SIZE] {
    let mut data = [(0.0_f32, 0.0_f32); FFT_SIZE];
    for (index, value) in input.iter().enumerate() {
        data[index].0 = *value;
    }

    let mut j = 0usize;
    for i in 1..FFT_SIZE {
        let mut bit = FFT_SIZE >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j ^= bit;
        if i < j {
            data.swap(i, j);
        }
    }

    let mut length = 2usize;
    while length <= FFT_SIZE {
        let angle = -2.0 * PI / length as f32;
        let w_length = (angle.cos(), angle.sin());
        let half = length / 2;
        let mut start = 0usize;
        while start < FFT_SIZE {
            let mut w = (1.0_f32, 0.0_f32);
            for offset in 0..half {
                let even = data[start + offset];
                let odd_raw = data[start + offset + half];
                let odd = (
                    odd_raw.0 * w.0 - odd_raw.1 * w.1,
                    odd_raw.0 * w.1 + odd_raw.1 * w.0,
                );
                data[start + offset] = (even.0 + odd.0, even.1 + odd.1);
                data[start + offset + half] = (even.0 - odd.0, even.1 - odd.1);
                w = (
                    w.0 * w_length.0 - w.1 * w_length.1,
                    w.0 * w_length.1 + w.1 * w_length.0,
                );
            }
            start += length;
        }
        length <<= 1;
    }
    data
}

pub struct SpectrumAnalyzer {
    smoothed: [f32; SPECTRUM_BINS],
}

impl Default for SpectrumAnalyzer {
    fn default() -> Self {
        Self {
            smoothed: [0.0; SPECTRUM_BINS],
        }
    }
}

impl SpectrumAnalyzer {
    pub fn reset(&mut self) {
        self.smoothed.fill(0.0);
    }

    /// Возвращает 128 байтов спектра (0..255), как `getByteFrequencyData`.
    pub fn analyze(&mut self, samples: &[f32; WAVEFORM_SAMPLES]) -> Vec<u8> {
        let mut windowed = [0.0_f32; FFT_SIZE];
        for index in 0..FFT_SIZE {
            let window = 0.5 - 0.5 * (2.0 * PI * index as f32 / (FFT_SIZE - 1) as f32).cos();
            windowed[index] = samples[index] * window;
        }
        let spectrum = fft_256(&windowed);
        let mut output = vec![0u8; SPECTRUM_BINS];
        let window_gain = 0.5;
        for bin in 0..SPECTRUM_BINS {
            let (re, im) = spectrum[bin];
            let mut magnitude = (re * re + im * im).sqrt() / (FFT_SIZE as f32 * window_gain);
            if bin > 0 {
                magnitude *= 2.0;
            }
            let db = 20.0 * magnitude.max(1e-7).log10();
            let byte = ((db + 100.0) / 70.0 * 255.0).clamp(0.0, 255.0);
            // Кадры идут на 30 Гц; 0.67 ≈ 0.82² — прежняя инерция при 60 Гц.
            self.smoothed[bin] = self.smoothed[bin] * 0.67 + byte * 0.33;
            output[bin] = self.smoothed[bin].round().clamp(0.0, 255.0) as u8;
        }
        output
    }
}

pub fn waveform_bytes(samples: &[f32; WAVEFORM_SAMPLES]) -> Vec<u8> {
    samples
        .iter()
        .map(|&sample| {
            let clamped = if sample.is_finite() {
                sample.clamp(-1.0, 1.0)
            } else {
                0.0
            };
            ((clamped + 1.0) * 127.5).round().clamp(0.0, 255.0) as u8
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine(frequency: f32, sample_rate: f32, count: usize, amplitude: f32) -> Vec<f32> {
        (0..count)
            .map(|index| {
                amplitude * (2.0 * PI * frequency * index as f32 / sample_rate).sin()
            })
            .collect()
    }

    #[test]
    fn fft_finds_sine_peak_near_expected_bin() {
        let sample_rate = 48_000.0;
        let mut samples = [0.0_f32; FFT_SIZE];
        let values = sine(1_500.0, sample_rate, FFT_SIZE, 0.8);
        samples.copy_from_slice(&values);
        let mut analyzer = SpectrumAnalyzer::default();
        let spectrum = analyzer.analyze(&samples);
        assert_eq!(spectrum.len(), SPECTRUM_BINS);
        let (peak_index, _) = spectrum
            .iter()
            .enumerate()
            .max_by_key(|(_, value)| **value)
            .unwrap();
        let expected = (1_500.0 * FFT_SIZE as f32 / sample_rate).round() as usize;
        assert!(
            peak_index.abs_diff(expected) <= 1,
            "peak {peak_index}, expected {expected}"
        );
        assert!(spectrum.iter().all(|value| *value <= 255));
    }

    #[test]
    fn waveform_bytes_are_centered_and_clamped() {
        let mut samples = [0.0_f32; WAVEFORM_SAMPLES];
        samples[0] = -1.0;
        samples[1] = 0.0;
        samples[2] = 1.0;
        samples[3] = 5.0;
        let bytes = waveform_bytes(&samples);
        assert_eq!(bytes[0], 0);
        assert!((127..=128).contains(&bytes[1]));
        assert_eq!(bytes[2], 255);
        assert_eq!(bytes[3], 255);
    }

    #[test]
    fn bass_and_lofi_change_the_signal_spectrum() {
        let sample_rate = 48_000u32;
        let mut chain = DspChain::new(sample_rate);
        let params = FxParams {
            bass: true,
            bass_gain: 12.0,
            ..FxParams::default()
        };
        for _ in 0..20 {
            chain.update(params, 256);
        }
        let low = sine(60.0, sample_rate as f32, 4_800, 0.2);
        let high = sine(8_000.0, sample_rate as f32, 4_800, 0.2);
        let low_rms = rms(&mut chain, &low);
        let high_rms = rms(&mut chain, &high);
        assert!(low_rms > 0.2, "low rms {low_rms}");

        let mut lofi = DspChain::new(sample_rate);
        let lofi_params = FxParams {
            lofi: true,
            ..FxParams::default()
        };
        for _ in 0..40 {
            lofi.update(lofi_params, 256);
        }
        let lofi_high = rms(&mut lofi, &high);
        assert!(lofi_high < high_rms, "lofi_high {lofi_high}, dry {high_rms}");
    }

    fn rms(chain: &mut DspChain, input: &[f32]) -> f32 {
        let mut sum = 0.0_f64;
        let mut count = 0usize;
        for (index, &sample) in input.iter().enumerate() {
            let (left, _) = chain.process_frame(sample, sample);
            if index > input.len() / 2 {
                sum += f64::from(left) * f64::from(left);
                count += 1;
            }
        }
        (sum / count.max(1) as f64).sqrt() as f32
    }

    #[test]
    fn reverb_leaves_a_tail_after_impulse() {
        let mut chain = DspChain::new(48_000);
        let params = FxParams {
            reverb: true,
            reverb_mix: 0.8,
            ..FxParams::default()
        };
        for _ in 0..20 {
            chain.update(params, 256);
        }
        let _ = chain.process_frame(1.0, 1.0);
        let mut energy = 0.0_f32;
        for _ in 0..48_000 {
            let (left, right) = chain.process_frame(0.0, 0.0);
            energy += left.abs() + right.abs();
        }
        assert!(energy > 0.01, "reverb tail energy {energy}");
    }

    #[test]
    fn pan8d_moves_energy_between_channels() {
        let mut chain = DspChain::new(48_000);
        let params = FxParams {
            pan8d: true,
            ..FxParams::default()
        };
        for _ in 0..40 {
            chain.update(params, 256);
        }
        let mut left_energy = 0.0_f32;
        let mut right_energy = 0.0_f32;
        for index in 0..48_000 {
            let input = 0.5 * (2.0 * PI * 440.0 * index as f32 / 48_000.0).sin();
            let (left, right) = chain.process_frame(input, input);
            left_energy += left.abs();
            right_energy += right.abs();
        }
        assert!((left_energy - right_energy).abs() > 1.0);
    }

    #[test]
    fn visualizer_buffer_returns_latest_samples_in_order() {
        let mut buffer = VisualizerBuffer::new();
        let input: Vec<f32> = (0..600).map(|index| index as f32).collect();
        buffer.push(&input);
        let latest = buffer.latest();
        assert_eq!(latest.len(), WAVEFORM_SAMPLES);
        assert_eq!(latest[0], (600 - WAVEFORM_SAMPLES) as f32);
        assert_eq!(latest[WAVEFORM_SAMPLES - 1], 599.0);
    }
}
