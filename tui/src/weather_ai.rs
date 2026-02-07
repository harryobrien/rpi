use std::collections::VecDeque;
use std::path::Path;
use std::time::Instant;

use ndarray::Array2;
use serde::Serialize;
use tract_tflite::prelude::*;

use crate::SensorData;

const MIN_READINGS: usize = 30;
const READINGS_30_MIN: usize = 900;
const READINGS_60_MIN: usize = 1800;

const FEATURE_MEAN: [f32; 9] = [
    25.010_3,
    62.548_775,
    1_010.070_4,
    0.008_524_707,
    -0.004_526_028_4,
    0.001_649_051_7,
    -0.023_451_375,
    -0.076_562_67,
    -0.001_189_715,
];
const FEATURE_STD: [f32; 9] = [
    5.771_3,
    18.790_297,
    17.279_808,
    1.729_423_8,
    5.776_520_7,
    2.887_064_7,
    2.892_401_7,
    8.660_1,
    4.614_382_7,
];

const RAIN_THRESHOLD: f32 = 0.5;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum WeatherOutlook {
    Sunny,
    Cloudy,
    RainLikely,
    StormLikely,
}

impl WeatherOutlook {
    pub fn as_str(&self) -> &'static str {
        match self {
            WeatherOutlook::Sunny => "Sunny",
            WeatherOutlook::Cloudy => "Cloudy",
            WeatherOutlook::RainLikely => "Rain Likely",
            WeatherOutlook::StormLikely => "Storm Likely",
        }
    }

    pub fn symbol(&self) -> &'static str {
        match self {
            WeatherOutlook::Sunny => "~",
            WeatherOutlook::Cloudy => "%%",
            WeatherOutlook::RainLikely => "///",
            WeatherOutlook::StormLikely => "!*!",
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct WeatherPrediction {
    pub rain_probability: f32,
    pub rain_in_1_2_hours: bool,
    pub outlook: WeatherOutlook,
    pub confidence: f32,
}

struct SensorReading {
    temperature: f32,
    humidity: f32,
    pressure: f32,
    #[allow(dead_code)]
    timestamp: Instant,
}

pub struct SensorWindow {
    readings: VecDeque<SensorReading>,
    capacity: usize,
}

impl SensorWindow {
    pub fn new() -> Self {
        Self {
            readings: VecDeque::with_capacity(READINGS_60_MIN + 1),
            capacity: READINGS_60_MIN + 1,
        }
    }

    pub fn push(&mut self, data: &SensorData) {
        if self.readings.len() >= self.capacity {
            self.readings.pop_front();
        }
        self.readings.push_back(SensorReading {
            temperature: data.temperature,
            humidity: data.humidity,
            pressure: data.pressure,
            timestamp: data.timestamp,
        });
    }

    pub fn len(&self) -> usize {
        self.readings.len()
    }

    pub fn has_min_readings(&self) -> bool {
        self.readings.len() >= MIN_READINGS
    }

    pub fn extract_features(&self) -> Option<[f32; 9]> {
        if self.readings.is_empty() {
            return None;
        }

        let current = self.readings.back()?;
        let len = self.readings.len();

        let idx_30 = len.saturating_sub(READINGS_30_MIN);
        let reading_30 = &self.readings[idx_30];

        let idx_60 = 0;
        let reading_60 = &self.readings[idx_60];

        let temp_delta_30 = current.temperature - reading_30.temperature;
        let humidity_delta_30 = current.humidity - reading_30.humidity;
        let pressure_delta_30 = current.pressure - reading_30.pressure;

        let temp_delta_60 = current.temperature - reading_60.temperature;
        let humidity_delta_60 = current.humidity - reading_60.humidity;
        let pressure_delta_60 = current.pressure - reading_60.pressure;

        Some([
            current.temperature,
            current.humidity,
            current.pressure,
            temp_delta_30,
            humidity_delta_30,
            pressure_delta_30,
            temp_delta_60,
            humidity_delta_60,
            pressure_delta_60,
        ])
    }
}

type TractModel = SimplePlan<TypedFact, Box<dyn TypedOp>, Graph<TypedFact, Box<dyn TypedOp>>>;

pub struct WeatherPredictor {
    model: TractModel,
    window: SensorWindow,
    last_prediction: Option<Instant>,
}

impl WeatherPredictor {
    pub fn load(model_path: &Path) -> Result<Self, String> {
        let model = tract_tflite::tflite()
            .model_for_path(model_path)
            .map_err(|e| format!("Failed to load model: {}", e))?
            .into_optimized()
            .map_err(|e| format!("Failed to optimize model: {}", e))?
            .into_runnable()
            .map_err(|e| format!("Failed to make model runnable: {}", e))?;

        Ok(Self {
            model,
            window: SensorWindow::new(),
            last_prediction: None,
        })
    }

    pub fn update(&mut self, data: &SensorData) {
        self.window.push(data);
    }

    pub fn should_predict(&self, interval_secs: u64) -> bool {
        match self.last_prediction {
            None => self.window.has_min_readings(),
            Some(last) => {
                self.window.has_min_readings() && last.elapsed().as_secs() >= interval_secs
            }
        }
    }

    pub fn predict(&mut self) -> Option<WeatherPrediction> {
        let features = self.window.extract_features()?;

        let normalized: Vec<f32> = features
            .iter()
            .zip(FEATURE_MEAN.iter())
            .zip(FEATURE_STD.iter())
            .map(|((&f, &mean), &std)| (f - mean) / std)
            .collect();

        let input = Array2::from_shape_vec((1, 9), normalized)
            .ok()?
            .into_tensor();

        let result = self.model.run(tvec!(input.into())).ok()?;
        let output = result[0].to_array_view::<f32>().ok()?;

        let rain_prob_raw = output[[0, 0]];
        let rain_probability = sigmoid(rain_prob_raw).clamp(0.0, 1.0);

        let outlook_logits = [
            output[[0, 1]],
            output[[0, 2]],
            output[[0, 3]],
            output[[0, 4]],
        ];
        let (outlook_idx, confidence) = softmax_with_confidence(&outlook_logits);

        let outlook = match outlook_idx {
            0 => WeatherOutlook::Sunny,
            1 => WeatherOutlook::Cloudy,
            2 => WeatherOutlook::RainLikely,
            3 => WeatherOutlook::StormLikely,
            _ => WeatherOutlook::Cloudy,
        };

        self.last_prediction = Some(Instant::now());

        Some(WeatherPrediction {
            rain_probability,
            rain_in_1_2_hours: rain_probability > RAIN_THRESHOLD,
            outlook,
            confidence,
        })
    }

    pub fn readings_count(&self) -> usize {
        self.window.len()
    }

    pub fn min_readings(&self) -> usize {
        MIN_READINGS
    }
}

fn sigmoid(x: f32) -> f32 {
    1.0 / (1.0 + (-x).exp())
}

fn softmax_with_confidence(logits: &[f32; 4]) -> (usize, f32) {
    let max_logit = logits.iter().cloned().fold(f32::NEG_INFINITY, f32::max);
    let exp_sum: f32 = logits.iter().map(|&x| (x - max_logit).exp()).sum();
    let probs: Vec<f32> = logits
        .iter()
        .map(|&x| (x - max_logit).exp() / exp_sum)
        .collect();

    let (idx, &confidence) = probs
        .iter()
        .enumerate()
        .max_by(|a, b| a.1.partial_cmp(b.1).unwrap())
        .unwrap();

    (idx, confidence)
}
