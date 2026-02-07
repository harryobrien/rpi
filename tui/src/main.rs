use crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use ratatui::{
    DefaultTerminal, Frame,
    layout::{Constraint, Direction, Layout, Rect},
    style::{Color, Style, Stylize},
    symbols,
    text::{Line, Span},
    widgets::{Block, Borders, Paragraph, Sparkline, Wrap},
};
use serde::Serialize;
use std::path::Path;
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

mod azure_iot;
mod captive_portal;
mod config;
mod receiver;
mod weather_ai;
mod wifi;

use captive_portal::{CaptivePortal, WifiCredentials};
use receiver::spawn_receiver;
use weather_ai::{WeatherPrediction, WeatherPredictor};
use wifi::{AP_IP, AP_SSID};

#[tokio::main]
async fn main() -> color_eyre::Result<()> {
    color_eyre::install()?;

    let mut terminal = ratatui::init();
    terminal.clear()?;
    let result = App::new().await.run(terminal);
    ratatui::restore();
    result
}

const HISTORY_DURATION_SECS: u64 = 30 * 60;
const MAX_HISTORY: usize = 1800;
const PREDICTION_INTERVAL_SECS: u64 = 30;

#[derive(Debug)]
enum AppMode {
    Normal,
    AccessPoint,
    Connecting { ssid: String },
    ConnectionFailed { ssid: String, error: String },
}

#[derive(Clone, Serialize)]
pub struct SensorData {
    pub humidity: f32,
    pub temperature: f32,
    pub rain_amount: i32,
    pub raining: bool,
    pub gas: i32,
    pub pressure: f32,
    #[serde(skip)]
    pub timestamp: Instant,
}

impl Default for SensorData {
    fn default() -> Self {
        SensorData {
            humidity: 55.0,
            temperature: 22.0,
            rain_amount: 1000,
            raining: false,
            gas: 176,
            pressure: 1013.0,
            timestamp: Instant::now(),
        }
    }
}

#[derive(Clone, Copy)]
struct HistoryEntry<T: Copy> {
    value: T,
    timestamp: Instant,
}

impl<T: Copy> HistoryEntry<T> {
    fn new(value: T, timestamp: Instant) -> Self {
        Self { value, timestamp }
    }
}

pub struct App {
    running: bool,
    mode: AppMode,
    portal: Option<CaptivePortal>,
    wifi_rx: Option<Receiver<WifiCredentials>>,
    sensor_rx: Option<tokio::sync::broadcast::Receiver<SensorData>>,
    status_message: Option<String>,
    azure_error: Option<String>,
    humidity: Option<f32>,
    humidity_history: Vec<HistoryEntry<f32>>,
    temperature: Option<f32>,
    temperature_history: Vec<HistoryEntry<f32>>,
    raining: Option<bool>,
    rain_history: Vec<HistoryEntry<u8>>,
    gas_mq2: Option<f32>,
    gas_history: Vec<HistoryEntry<f32>>,
    pressure: Option<f32>,
    pressure_history: Vec<HistoryEntry<f32>>,
    connection_start: Option<Instant>,
    weather_predictor: Option<WeatherPredictor>,
    current_prediction: Option<WeatherPrediction>,
    prediction_tx: Option<tokio::sync::broadcast::Sender<WeatherPrediction>>,
}

impl Default for App {
    fn default() -> Self {
        Self {
            running: false,
            mode: AppMode::Normal,
            portal: None,
            wifi_rx: None,
            sensor_rx: None,
            status_message: None,
            azure_error: None,
            humidity: None,
            humidity_history: Vec::with_capacity(MAX_HISTORY),
            temperature: None,
            temperature_history: Vec::with_capacity(MAX_HISTORY),
            raining: None,
            rain_history: Vec::with_capacity(MAX_HISTORY),
            gas_mq2: None,
            gas_history: Vec::with_capacity(MAX_HISTORY),
            pressure: None,
            pressure_history: Vec::with_capacity(MAX_HISTORY),
            connection_start: None,
            weather_predictor: None,
            current_prediction: None,
            prediction_tx: None,
        }
    }
}

impl App {
    pub async fn new() -> Self {
        let mut app = Self::default();

        let azure_config = match config::load_and_validate_config() {
            Ok(config) => Some(config),
            Err(e) => {
                app.azure_error = Some(format!("{} Contact support.", e));
                None
            }
        };

        let model_path = config::get_model_path();
        if Path::new(&model_path).exists()
            && let Ok(predictor) = WeatherPredictor::load(Path::new(&model_path))
        {
            app.weather_predictor = Some(predictor);
            let (tx, _) = tokio::sync::broadcast::channel(16);
            app.prediction_tx = Some(tx);
        }

        match wifi::check_connection() {
            Ok(true) => {
                app.mode = AppMode::Normal;
                let sensor_tx = spawn_receiver();

                if let Some(config) = azure_config {
                    let sensor_rx = sensor_tx.subscribe();
                    let prediction_rx = app
                        .prediction_tx
                        .as_ref()
                        .map(|tx| tx.subscribe())
                        .unwrap_or_else(|| {
                            let (tx, rx) = tokio::sync::broadcast::channel(1);
                            drop(tx);
                            rx
                        });

                    if let Err(e) =
                        azure_iot::connect_and_send(config, sensor_rx, prediction_rx).await
                    {
                        app.azure_error = Some(format!("{} Contact support.", e));
                    }
                }

                app.sensor_rx = Some(sensor_tx.subscribe());
            }
            Ok(false) | Err(_) => {
                app.start_ap_mode();
            }
        }

        app
    }

    fn start_ap_mode(&mut self) {
        self.status_message = Some("Starting access point...".to_string());

        if let Err(e) = wifi::start_access_point() {
            self.status_message = Some(format!("Failed to start AP: {}", e));
            return;
        }

        match CaptivePortal::start() {
            Ok((portal, rx)) => {
                self.portal = Some(portal);
                self.wifi_rx = Some(rx);
                self.mode = AppMode::AccessPoint;
                self.status_message = Some("Waiting for configuration...".to_string());
            }
            Err(e) => {
                self.status_message = Some(format!("Failed to start portal: {}", e));
                let _ = wifi::stop_access_point();
            }
        }
    }

    fn stop_ap_mode(&mut self) {
        if let Some(mut portal) = self.portal.take() {
            portal.stop();
        }
        self.wifi_rx = None;
        let _ = wifi::stop_access_point();
    }

    fn attempt_connection(&mut self, ssid: String, password: String) {
        self.mode = AppMode::Connecting { ssid: ssid.clone() };
        self.status_message = Some(format!("Connecting to {}...", ssid));
        self.connection_start = Some(Instant::now());

        if let Some(mut portal) = self.portal.take() {
            portal.stop();
        }
        self.wifi_rx = None;

        match wifi::connect_to_network(&ssid, &password) {
            Ok(true) => {
                self.mode = AppMode::Normal;
                self.status_message = Some(format!("Connected to {}", ssid));
                self.connection_start = None;
                let _ = wifi::cleanup_access_point();

                let sensor_tx = spawn_receiver();
                self.sensor_rx = Some(sensor_tx.subscribe());
            }
            Ok(false) => {
                self.mode = AppMode::ConnectionFailed {
                    ssid,
                    error: "Connection failed - please check password".to_string(),
                };
                self.connection_start = None;
            }
            Err(e) => {
                self.mode = AppMode::ConnectionFailed {
                    ssid,
                    error: e.to_string(),
                };
                self.connection_start = None;
            }
        }
    }

    pub fn run(mut self, mut terminal: DefaultTerminal) -> color_eyre::Result<()> {
        self.running = true;

        while self.running {
            match &self.mode {
                AppMode::Normal => {
                    self.update_sensor_data();
                }
                AppMode::AccessPoint => {
                    if let Some(ref rx) = self.wifi_rx
                        && let Ok(creds) = rx.try_recv()
                    {
                        let ssid = creds.ssid.clone();
                        let password = creds.password.clone();
                        self.attempt_connection(ssid, password);
                    }
                }
                AppMode::Connecting { .. } => {}
                AppMode::ConnectionFailed { .. } => {
                    if self.connection_start.is_none() {
                        self.connection_start = Some(Instant::now());
                    }
                    if let Some(start) = self.connection_start
                        && start.elapsed() >= Duration::from_secs(5)
                    {
                        self.connection_start = None;
                        self.start_ap_mode();
                    }
                }
            }

            terminal.draw(|frame| self.render(frame))?;
            self.handle_crossterm_events()?;
        }

        self.stop_ap_mode();

        Ok(())
    }

    fn update_sensor_data(&mut self) {
        let Some(ref mut rx) = self.sensor_rx else {
            return;
        };

        fn push_history<T: Copy>(history: &mut Vec<HistoryEntry<T>>, value: T, timestamp: Instant) {
            let cutoff = timestamp - Duration::from_secs(HISTORY_DURATION_SECS);
            history.retain(|entry| entry.timestamp > cutoff);

            while history.len() >= MAX_HISTORY {
                history.remove(0);
            }
            history.push(HistoryEntry::new(value, timestamp));
        }

        let data = match rx.try_recv() {
            Ok(data) => data,
            Err(tokio::sync::broadcast::error::TryRecvError::Lagged(_)) => match rx.try_recv() {
                Ok(data) => data,
                Err(_) => return,
            },
            Err(_) => return,
        };

        self.temperature = Some(data.temperature);
        self.humidity = Some(data.humidity);
        self.pressure = Some(data.pressure);
        self.gas_mq2 = Some(data.gas as f32);
        self.raining = Some(data.raining);

        let timestamp = data.timestamp;
        push_history(&mut self.temperature_history, data.temperature, timestamp);
        push_history(&mut self.humidity_history, data.humidity, timestamp);
        push_history(&mut self.pressure_history, data.pressure, timestamp);
        push_history(&mut self.gas_history, data.gas as f32, timestamp);
        push_history(
            &mut self.rain_history,
            if data.raining { 1u8 } else { 0u8 },
            timestamp,
        );

        if let Some(ref mut predictor) = self.weather_predictor {
            predictor.update(&data);

            if predictor.should_predict(PREDICTION_INTERVAL_SECS)
                && let Some(prediction) = predictor.predict()
            {
                if let Some(ref tx) = self.prediction_tx {
                    let _ = tx.send(prediction.clone());
                }
                self.current_prediction = Some(prediction);
            }
        }
    }

    fn render(&mut self, frame: &mut Frame) {
        frame.render_widget(
            Block::default().style(Style::default().bg(Color::Black)),
            frame.area(),
        );

        match &self.mode {
            AppMode::Normal => self.render_normal_mode(frame),
            AppMode::AccessPoint => self.render_ap_mode(frame),
            AppMode::Connecting { ssid } => self.render_connecting_mode(frame, ssid.clone()),
            AppMode::ConnectionFailed { ssid, error } => {
                self.render_connection_failed(frame, ssid.clone(), error.clone())
            }
        }

        if let Some(ref error) = self.azure_error {
            self.render_error_banner(frame, error);
        }
    }

    fn render_error_banner(&self, frame: &mut Frame, error: &str) {
        let area = frame.area();
        let banner_height = 3;

        if area.height < banner_height {
            return;
        }

        let banner_area = Rect {
            x: area.x,
            y: area.height - banner_height,
            width: area.width,
            height: banner_height,
        };

        let block = Block::default()
            .borders(Borders::ALL)
            .border_style(Style::default().fg(Color::Red));

        let text = Paragraph::new(Line::from(vec![
            Span::styled("! ", Style::default().fg(Color::Red).bold()),
            Span::styled(error, Style::default().fg(Color::Red)),
        ]))
        .block(block)
        .centered()
        .wrap(Wrap { trim: true });

        frame.render_widget(text, banner_area);
    }

    fn render_normal_mode(&self, frame: &mut Frame) {
        let main_layout = Layout::default()
            .direction(Direction::Vertical)
            .constraints([
                Constraint::Length(3),
                Constraint::Min(5),
                Constraint::Min(5),
                Constraint::Length(4),
            ])
            .split(frame.area());

        let title_block = Block::default()
            .borders(Borders::ALL)
            .style(Style::default());
        let title = Paragraph::new(Line::from(vec![Span::styled(
            format!(" Atmospheric Monitoring Station ({:?}) ", &self.mode),
            Style::default().fg(Color::Cyan).bold(),
        )]))
        .centered()
        .block(title_block);
        frame.render_widget(title, main_layout[0]);

        let top_row = Layout::default()
            .direction(Direction::Horizontal)
            .constraints([
                Constraint::Ratio(1, 3),
                Constraint::Ratio(1, 3),
                Constraint::Ratio(1, 3),
            ])
            .split(main_layout[1]);

        let bottom_row = Layout::default()
            .direction(Direction::Horizontal)
            .constraints([Constraint::Percentage(50), Constraint::Percentage(50)])
            .split(main_layout[2]);

        self.render_sensor_panel(
            frame,
            top_row[0],
            " Temperature ",
            self.temperature.map(|t| format!("{:.1}C", t)),
            &self.temperature_history,
            Color::Yellow,
            15.0,
            35.0,
        );

        self.render_sensor_panel(
            frame,
            top_row[1],
            " Humidity ",
            self.humidity.map(|h| format!("{:.1}%", h)),
            &self.humidity_history,
            Color::Blue,
            30.0,
            80.0,
        );

        self.render_sensor_panel(
            frame,
            top_row[2],
            " Pressure ",
            self.pressure.map(|p| format!("{:.1} hPa", p)),
            &self.pressure_history,
            Color::Green,
            980.0,
            1040.0,
        );

        self.render_rain_panel(frame, bottom_row[0]);

        self.render_gas_panel(frame, bottom_row[1]);

        self.render_prediction_panel(frame, main_layout[3]);
    }

    fn render_rain_panel(&self, frame: &mut Frame, area: Rect) {
        let rain_value = match self.raining {
            Some(true) => "YES",
            Some(false) => "NO",
            None => "---",
        };
        let rain_color = match self.raining {
            Some(true) => Color::Cyan,
            Some(false) => Color::Green,
            None => Color::Gray,
        };

        let rain_block = Block::default()
            .title(Line::from(" Rain Sensor ").bold().fg(Color::Cyan))
            .borders(Borders::ALL)
            .border_style(Style::default().fg(Color::Cyan));
        frame.render_widget(rain_block, area);

        let rain_inner = Block::default().borders(Borders::ALL).inner(area);
        let rain_inner_layout = Layout::default()
            .direction(Direction::Vertical)
            .constraints([Constraint::Length(1), Constraint::Min(1)])
            .split(rain_inner);

        let rain_widget = Paragraph::new(Line::from(vec![Span::styled(
            rain_value,
            Style::default().fg(rain_color).bold(),
        )]))
        .centered();
        frame.render_widget(rain_widget, rain_inner_layout[0]);

        let rain_target_width = rain_inner_layout[1].width as usize;
        let rain_resampled =
            Self::resample_timestamped_history(&self.rain_history, rain_target_width, |v| v as u64);
        let rain_sparkline = Sparkline::default()
            .data(&rain_resampled)
            .max(1)
            .style(Style::default().fg(Color::Cyan))
            .bar_set(Self::simple_bar_set());
        frame.render_widget(rain_sparkline, rain_inner_layout[1]);
    }

    fn render_gas_panel(&self, frame: &mut Frame, area: Rect) {
        let gas_color = match self.gas_mq2 {
            Some(g) if g > 1000.0 => Color::Red,
            Some(g) if g > 500.0 => Color::Yellow,
            Some(_) => Color::Green,
            None => Color::Gray,
        };

        let gas_block = Block::default()
            .title(Line::from(" Gas (MQ2) ").bold().fg(Color::Magenta))
            .borders(Borders::ALL)
            .border_style(Style::default().fg(Color::Magenta));
        frame.render_widget(gas_block, area);

        let gas_inner = Block::default().borders(Borders::ALL).inner(area);
        let gas_inner_layout = Layout::default()
            .direction(Direction::Vertical)
            .constraints([Constraint::Length(1), Constraint::Min(1)])
            .split(gas_inner);

        let gas_value = match self.gas_mq2 {
            Some(g) => format!("{:.2} ppm", g),
            None => "--.-- ppm".to_string(),
        };
        let gas_widget = Paragraph::new(Line::from(vec![Span::styled(
            gas_value,
            Style::default().fg(gas_color).bold(),
        )]))
        .centered();
        frame.render_widget(gas_widget, gas_inner_layout[0]);

        let gas_target_width = gas_inner_layout[1].width as usize;
        let gas_resampled =
            Self::resample_timestamped_history(&self.gas_history, gas_target_width, |v| {
                let scaled = (v - 50.0) * 10.0;
                if scaled < 0.0 { 0u64 } else { scaled as u64 }
            });
        let gas_sparkline = Sparkline::default()
            .data(&gas_resampled)
            .max(2500)
            .style(Style::default().fg(Color::Magenta))
            .bar_set(Self::simple_bar_set());
        frame.render_widget(gas_sparkline, gas_inner_layout[1]);
    }

    fn render_prediction_panel(&self, frame: &mut Frame, area: Rect) {
        let block = Block::default()
            .title(
                Line::from(" Weather Prediction (1-2 hr) ")
                    .bold()
                    .fg(Color::LightBlue),
            )
            .borders(Borders::ALL)
            .border_style(Style::default().fg(Color::LightBlue));
        frame.render_widget(block, area);

        let inner = Block::default().borders(Borders::ALL).inner(area);

        let content = if self.weather_predictor.is_none() {
            Line::from(vec![Span::styled(
                "Model not loaded",
                Style::default().fg(Color::Gray),
            )])
        } else if let Some(ref predictor) = self.weather_predictor
            && predictor.readings_count() < predictor.min_readings()
        {
            let count = predictor.readings_count();
            let min = predictor.min_readings();
            Line::from(vec![Span::styled(
                format!("Collecting data... ({}/{})", count, min),
                Style::default().fg(Color::Yellow),
            )])
        } else if let Some(ref prediction) = self.current_prediction {
            let rain_pct = (prediction.rain_probability * 100.0) as u8;
            let rain_color = if prediction.rain_in_1_2_hours {
                Color::Cyan
            } else {
                Color::Green
            };

            let outlook_color = match prediction.outlook {
                weather_ai::WeatherOutlook::Sunny => Color::Yellow,
                weather_ai::WeatherOutlook::Cloudy => Color::Gray,
                weather_ai::WeatherOutlook::RainLikely => Color::Cyan,
                weather_ai::WeatherOutlook::StormLikely => Color::Red,
            };

            Line::from(vec![
                Span::styled("Rain: ", Style::default().fg(Color::White)),
                Span::styled(
                    format!("{}%", rain_pct),
                    Style::default().fg(rain_color).bold(),
                ),
                Span::raw("  |  "),
                Span::styled("Outlook: ", Style::default().fg(Color::White)),
                Span::styled(
                    format!(
                        "{} {}",
                        prediction.outlook.symbol(),
                        prediction.outlook.as_str()
                    ),
                    Style::default().fg(outlook_color).bold(),
                ),
                Span::raw("  |  "),
                Span::styled("Confidence: ", Style::default().fg(Color::White)),
                Span::styled(
                    format!("{:.0}%", prediction.confidence * 100.0),
                    Style::default().fg(Color::White),
                ),
            ])
        } else {
            Line::from(vec![Span::styled(
                "Waiting for prediction...",
                Style::default().fg(Color::Gray),
            )])
        };

        let paragraph = Paragraph::new(content).centered();
        frame.render_widget(paragraph, inner);
    }

    fn render_ap_mode(&self, frame: &mut Frame) {
        let area = frame.area();

        let block = Block::default()
            .title(
                Line::from(" Atmospheric Monitoring Station ")
                    .bold()
                    .fg(Color::Cyan),
            )
            .borders(Borders::ALL)
            .border_style(Style::default().fg(Color::Cyan));

        let inner = block.inner(area);
        frame.render_widget(block, area);

        let layout = Layout::default()
            .direction(Direction::Vertical)
            .constraints([
                Constraint::Length(2),
                Constraint::Length(3),
                Constraint::Length(2),
                Constraint::Length(3),
                Constraint::Length(3),
                Constraint::Length(2),
                Constraint::Length(3),
                Constraint::Length(3),
                Constraint::Length(2),
                Constraint::Length(3),
                Constraint::Min(1),
            ])
            .split(inner);

        let title = Paragraph::new(Line::from(vec![Span::styled(
            "WiFi Setup Required",
            Style::default().fg(Color::Yellow).bold(),
        )]))
        .centered();
        frame.render_widget(title, layout[1]);

        let step1 = Paragraph::new(Line::from(vec![
            Span::styled("1. ", Style::default().fg(Color::Cyan).bold()),
            Span::raw("Connect to WiFi network:"),
        ]))
        .centered();
        frame.render_widget(step1, layout[3]);

        let network_info = Paragraph::new(Line::from(vec![
            Span::styled("Network: ", Style::default().fg(Color::Gray)),
            Span::styled(
                format!("\"{}\"", AP_SSID),
                Style::default().fg(Color::White).bold(),
            ),
            Span::styled("  (no password)", Style::default().fg(Color::Gray)),
        ]))
        .centered();
        frame.render_widget(network_info, layout[4]);

        let step2 = Paragraph::new(Line::from(vec![
            Span::styled("2. ", Style::default().fg(Color::Cyan).bold()),
            Span::raw("Open your web browser and go to:"),
        ]))
        .centered();
        frame.render_widget(step2, layout[6]);

        let url = Paragraph::new(Line::from(vec![Span::styled(
            format!("http://{}", AP_IP),
            Style::default().fg(Color::Green).bold(),
        )]))
        .centered();
        frame.render_widget(url, layout[7]);

        let step3 = Paragraph::new(Line::from(vec![
            Span::styled("3. ", Style::default().fg(Color::Cyan).bold()),
            Span::raw("Enter your WiFi credentials in the form"),
        ]))
        .centered();
        frame.render_widget(step3, layout[9]);

        let status_text = self
            .status_message
            .as_deref()
            .unwrap_or("Waiting for configuration...");
        let status = Paragraph::new(Line::from(vec![
            Span::styled("Status: ", Style::default().fg(Color::Gray)),
            Span::styled(status_text, Style::default().fg(Color::Yellow)),
        ]))
        .centered();
        frame.render_widget(status, layout[10]);
    }

    fn render_connecting_mode(&self, frame: &mut Frame, ssid: String) {
        let area = frame.area();

        let block = Block::default()
            .title(
                Line::from(" Atmospheric Monitoring Station ")
                    .bold()
                    .fg(Color::Cyan),
            )
            .borders(Borders::ALL)
            .border_style(Style::default().fg(Color::Cyan));

        let inner = block.inner(area);
        frame.render_widget(block, area);

        let layout = Layout::default()
            .direction(Direction::Vertical)
            .constraints([
                Constraint::Percentage(40),
                Constraint::Length(3),
                Constraint::Length(2),
                Constraint::Length(3),
                Constraint::Percentage(40),
            ])
            .split(inner);

        let title = Paragraph::new(Line::from(vec![Span::styled(
            "Connecting...",
            Style::default().fg(Color::Yellow).bold(),
        )]))
        .centered();
        frame.render_widget(title, layout[1]);

        let info = Paragraph::new(Line::from(vec![
            Span::raw("Attempting to connect to "),
            Span::styled(
                format!("\"{}\"", ssid),
                Style::default().fg(Color::Cyan).bold(),
            ),
        ]))
        .centered();
        frame.render_widget(info, layout[3]);
    }

    fn render_connection_failed(&self, frame: &mut Frame, ssid: String, error: String) {
        let area = frame.area();

        let block = Block::default()
            .title(
                Line::from(" Atmospheric Monitoring Station ")
                    .bold()
                    .fg(Color::Cyan),
            )
            .borders(Borders::ALL)
            .border_style(Style::default().fg(Color::Red));

        let inner = block.inner(area);
        frame.render_widget(block, area);

        let layout = Layout::default()
            .direction(Direction::Vertical)
            .constraints([
                Constraint::Percentage(30),
                Constraint::Length(3),
                Constraint::Length(2),
                Constraint::Length(3),
                Constraint::Length(2),
                Constraint::Length(3),
                Constraint::Percentage(30),
            ])
            .split(inner);

        let title = Paragraph::new(Line::from(vec![Span::styled(
            "Connection Failed",
            Style::default().fg(Color::Red).bold(),
        )]))
        .centered();
        frame.render_widget(title, layout[1]);

        let network = Paragraph::new(Line::from(vec![
            Span::raw("Could not connect to "),
            Span::styled(
                format!("\"{}\"", ssid),
                Style::default().fg(Color::Cyan).bold(),
            ),
        ]))
        .centered();
        frame.render_widget(network, layout[3]);

        let error_text = Paragraph::new(Line::from(vec![Span::styled(
            error,
            Style::default().fg(Color::Red),
        )]))
        .centered()
        .wrap(Wrap { trim: true });
        frame.render_widget(error_text, layout[5]);
    }

    #[allow(clippy::too_many_arguments)]
    fn render_sensor_panel(
        &self,
        frame: &mut Frame,
        area: Rect,
        title: &str,
        value: Option<String>,
        history: &[HistoryEntry<f32>],
        color: Color,
        min_val: f32,
        max_val: f32,
    ) {
        let block = Block::default()
            .title(Line::from(title).bold().fg(color))
            .borders(Borders::ALL)
            .border_style(Style::default().fg(color));
        frame.render_widget(block, area);

        let inner = Block::default().borders(Borders::ALL).inner(area);
        let inner_layout = Layout::default()
            .direction(Direction::Vertical)
            .constraints([Constraint::Length(1), Constraint::Min(1)])
            .split(inner);

        let display_value = value.unwrap_or_else(|| "---".to_string());
        let value_widget = Paragraph::new(Line::from(vec![Span::styled(
            display_value,
            Style::default().fg(Color::White).bold(),
        )]))
        .centered();
        frame.render_widget(value_widget, inner_layout[0]);

        let target_width = inner_layout[1].width as usize;
        let scale = 100.0 / (max_val - min_val);
        let data = Self::resample_timestamped_history(history, target_width, |v| {
            ((v - min_val) * scale).clamp(0.0, 100.0) as u64
        });
        let sparkline = Sparkline::default()
            .data(&data)
            .max(100)
            .style(Style::default().fg(color))
            .bar_set(Self::simple_bar_set());
        frame.render_widget(sparkline, inner_layout[1]);
    }

    fn simple_bar_set() -> symbols::bar::Set {
        symbols::bar::Set {
            empty: " ",
            one_eighth: " ",
            one_quarter: " ",
            three_eighths: " ",
            half: "█",
            five_eighths: "█",
            three_quarters: "█",
            seven_eighths: "█",
            full: "█",
        }
    }

    fn resample_timestamped_history<T: Copy>(
        history: &[HistoryEntry<T>],
        target_width: usize,
        value_to_u64: impl Fn(T) -> u64,
    ) -> Vec<u64> {
        if target_width == 0 {
            return vec![];
        }

        if history.is_empty() {
            return vec![0; target_width];
        }

        let now = Instant::now();
        let duration = Duration::from_secs(HISTORY_DURATION_SECS);
        let start_time = now - duration;

        let bucket_duration_secs = HISTORY_DURATION_SECS as f64 / target_width as f64;
        let mut buckets: Vec<Vec<f64>> = vec![Vec::new(); target_width];

        for entry in history {
            if entry.timestamp < start_time {
                continue;
            }

            let elapsed = entry.timestamp.duration_since(start_time).as_secs_f64();
            let bucket_idx = (elapsed / bucket_duration_secs) as usize;
            let bucket_idx = bucket_idx.min(target_width - 1);

            buckets[bucket_idx].push(value_to_u64(entry.value) as f64);
        }

        let values: Vec<Option<f64>> = buckets
            .iter()
            .map(|bucket| {
                if bucket.is_empty() {
                    None
                } else {
                    Some(bucket.iter().sum::<f64>() / bucket.len() as f64)
                }
            })
            .collect();

        let first_value_idx = values.iter().position(|v| v.is_some());
        let last_value_idx = values.iter().rposition(|v| v.is_some());

        if let (Some(first_idx), Some(last_idx)) = (first_value_idx, last_value_idx) {
            let mut result = Vec::with_capacity(target_width);

            let first_value = values[first_idx].unwrap();
            let last_value = values[last_idx].unwrap();

            for i in 0..target_width {
                let value = if i < first_idx {
                    first_value
                } else if i > last_idx {
                    last_value
                } else if let Some(v) = values[i] {
                    v
                } else {
                    let mut prev_idx = i;
                    let mut next_idx = i;

                    while prev_idx > 0 && values[prev_idx].is_none() {
                        prev_idx -= 1;
                    }
                    while next_idx < target_width - 1 && values[next_idx].is_none() {
                        next_idx += 1;
                    }

                    let prev_val = values[prev_idx].unwrap_or(0.0);
                    let next_val = values[next_idx].unwrap_or(prev_val);

                    if next_idx == prev_idx {
                        prev_val
                    } else {
                        let t = (i - prev_idx) as f64 / (next_idx - prev_idx) as f64;
                        prev_val + t * (next_val - prev_val)
                    }
                };

                result.push(value as u64);
            }

            result
        } else {
            vec![0; target_width]
        }
    }

    fn handle_crossterm_events(&mut self) -> color_eyre::Result<()> {
        if event::poll(Duration::from_millis(100))? {
            match event::read()? {
                Event::Key(key) if key.kind == KeyEventKind::Press => self.on_key_event(key),
                Event::Mouse(_) => {}
                Event::Resize(_, _) => {}
                _ => {}
            }
        }
        Ok(())
    }

    fn on_key_event(&mut self, key: KeyEvent) {
        match (key.modifiers, key.code) {
            (_, KeyCode::Esc | KeyCode::Char('q'))
            | (KeyModifiers::CONTROL, KeyCode::Char('c') | KeyCode::Char('C')) => self.quit(),
            _ => {}
        }
    }

    fn quit(&mut self) {
        self.running = false;
    }
}
