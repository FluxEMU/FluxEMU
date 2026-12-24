use nalgebra::SVector;
use serde::{Deserialize, Serialize};

use crate::SampleFormat;

/// Pulse wave generator
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PulseWave<S: SampleFormat, const CHANNELS: usize> {
    step: f32,
    phase: f32,
    amplitude: S,
    duty: f32,
}

impl<S: SampleFormat, const CHANNELS: usize> PulseWave<S, CHANNELS> {
    /// Create the pulse wave
    pub fn new(frequency: f32, sample_rate: f32, amplitude: S, duty: f32) -> Self {
        let step = frequency / sample_rate;

        Self {
            step,
            phase: 0.0,
            amplitude,
            duty,
        }
    }
}

impl<S: SampleFormat, const CHANNELS: usize> Iterator for PulseWave<S, CHANNELS> {
    type Item = SVector<S, CHANNELS>;

    fn next(&mut self) -> Option<Self::Item> {
        // A pulse wave toggles after the duty in phase
        let value = if self.phase < self.duty {
            S::equilibrium() + self.amplitude
        } else {
            S::equilibrium() - self.amplitude
        };

        self.phase = (self.phase + self.step) % 1.0;
        Some(SVector::<S, CHANNELS>::from_element(value))
    }
}
