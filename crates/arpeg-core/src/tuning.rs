//! Prepared tuning coordinates, retaining fractional pitch until MIDI encoding.

use ufor::tuning::Computed;

pub const TUNING_ERROR: &str = "tuning cannot be realized within MIDI destination limits";

#[derive(Clone, Debug)]
pub struct PreparedTuning {
    pub pitches: Vec<f64>,
    pub first_note: i64,
    pub period: Option<i64>,
    pub period_semitones: f64,
    pub computed: Option<Computed>,
}

impl PreparedTuning {
    pub fn pitch(&self, index: i128) -> Result<f64, &'static str> {
        let index = index - i128::from(self.first_note);
        if let Some(source) = &self.computed {
            if source.denominator_limit() == 0 {
                return Ok(self.pitches[0]
                    + index as f64 * self.period_semitones / source.notes_per_octave() as f64);
            }
            let ratio = source
                .evaluate(i64::try_from(index).map_err(|_| TUNING_ERROR)?)
                .map_err(|_| TUNING_ERROR)?;
            let logarithm = match ratio.rational() {
                Some(value) => {
                    (value.numerator() as f64).log2() - (value.denominator() as f64).log2()
                }
                None => ratio.as_f64().log2(),
            };
            return Ok(self.pitches[0] + 12.0 * logarithm);
        }
        match self.period {
            Some(period) => Ok(self.pitches[index.rem_euclid(i128::from(period)) as usize]
                + index.div_euclid(i128::from(period)) as f64 * self.period_semitones),
            None => self
                .pitches
                .get(usize::try_from(index).map_err(|_| TUNING_ERROR)?)
                .copied()
                .ok_or(TUNING_ERROR),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RealizedPitch {
    pub key: u8,
    pub tuning_semitones: f64,
}
