import { useId, useState, useEffect, useRef, useCallback } from "react";
import {
  LineChart,
  Line,
  XAxis,
  YAxis,
  CartesianGrid,
  Tooltip,
  ResponsiveContainer,
  BarChart,
  Bar,
} from "recharts";
import { FontAwesomeIcon } from "@fortawesome/react-fontawesome";
import {
  faTemperatureHalf,
  faDroplet,
  faGauge,
  faSmog,
  faCloudRain,
  faSun,
  faCloudShowersHeavy,
  faCloudSunRain,
  faCircleQuestion,
} from "@fortawesome/free-solid-svg-icons";
import "./App.css";

interface DeviceReading {
  deviceId: string;
  enqueuedTime: string;
  gas: number;
  humidity: number;
  id: string;
  pressure: number;
  rain_amount: number;
  raining: boolean;
  temperature: number;
}

interface WeatherPrediction {
  type: "weather_prediction";
  rainProbability: number;
  rainIn1To2Hours: boolean;
  outlook: "rain_likely" | "storm_likely" | "cloudy" | "sunny";
  confidence: number;
  enqueuedTime: string;
}

interface ChartData {
  time: string;
  fullTime: string;
  index: number;
  temperature: number;
  humidity: number;
  pressure: number;
  gas: number;
  rain_amount: number;
  raining: number;
}

interface ChartConfig {
  title: string;
  dataKey: keyof ChartData;
  color: string;
  type: "line" | "bar";
  domain?: [number | "auto", number | "auto"];
  ticks?: number[];
  formatValue?: (value: number) => string;
}

interface SensorConfig {
  key: keyof DeviceReading;
  label: string;
  shortLabel?: string;
  icon: typeof faTemperatureHalf;
  iconClass: string;
  formatValue: (reading: DeviceReading) => string;
  formatShortValue?: (reading: DeviceReading) => string;
  getIconClass?: (reading: DeviceReading) => string;
  getIcon?: (reading: DeviceReading) => typeof faTemperatureHalf;
}

const sensorConfigs: SensorConfig[] = [
  {
    key: "temperature",
    label: "Temperature",
    icon: faTemperatureHalf,
    iconClass: "temperature-icon",
    formatValue: (r) => `${r.temperature.toFixed(1)}°C`,
  },
  {
    key: "humidity",
    label: "Humidity",
    icon: faDroplet,
    iconClass: "humidity-icon",
    formatValue: (r) => `${r.humidity.toFixed(1)}%`,
  },
  {
    key: "pressure",
    label: "Pressure (hPa)",
    shortLabel: "Pressure",
    icon: faGauge,
    iconClass: "pressure-icon",
    formatValue: (r) => r.pressure.toFixed(1),
    formatShortValue: (r) => `${r.pressure.toFixed(1)} hPa`,
  },
  {
    key: "gas",
    label: "Gas Level",
    shortLabel: "Gas",
    icon: faSmog,
    iconClass: "gas-icon",
    formatValue: (r) => String(r.gas),
  },
  {
    key: "rain_amount",
    label: "Rain Amount",
    icon: faCloudRain,
    iconClass: "rain-icon",
    formatValue: (r) => String(r.rain_amount),
  },
  {
    key: "raining",
    label: "Raining",
    icon: faSun,
    iconClass: "raining-icon",
    formatValue: (r) => (r.raining ? "Yes" : "No"),
    getIconClass: (r) =>
      `raining-icon ${r.raining ? "raining-yes" : "raining-no"}`,
    getIcon: (r) => (r.raining ? faCloudShowersHeavy : faSun),
  },
];

const getShortLabel = (config: SensorConfig) =>
  config.shortLabel ?? config.label;
const getShortValue = (config: SensorConfig, reading: DeviceReading) =>
  config.formatShortValue
    ? config.formatShortValue(reading)
    : config.formatValue(reading);

const chartConfigs: ChartConfig[] = [
  {
    title: "Temperature (°C)",
    dataKey: "temperature",
    color: "#e74c3c",
    type: "line",
    domain: ["auto", "auto"],
  },
  {
    title: "Humidity (%)",
    dataKey: "humidity",
    color: "#3498db",
    type: "line",
    domain: ["auto", "auto"],
  },
  {
    title: "Pressure (hPa)",
    dataKey: "pressure",
    color: "#9b59b6",
    type: "line",
    domain: ["auto", "auto"],
  },
  {
    title: "Gas Level",
    dataKey: "gas",
    color: "#f39c12",
    type: "line",
    domain: ["auto", "auto"],
  },
  {
    title: "Rain Amount",
    dataKey: "rain_amount",
    color: "#1abc9c",
    type: "bar",
  },
  {
    title: "Raining Status",
    dataKey: "raining",
    color: "#2c3e50",
    type: "bar",
    domain: [0, 1],
    ticks: [0, 1],
    formatValue: (value: number) => (value === 1 ? "Yes" : "No"),
  },
];

interface SensorChartProps {
  config: ChartConfig;
  data: ChartData[];
}

function SensorChart({ config, data }: SensorChartProps) {
  const { title, dataKey, color, type, domain, ticks, formatValue } = config;

  const xAxisTickFormatter = (index: number) => data[index]?.time || "";

  return (
    <div className="card">
      <h3>{title}</h3>
      <ResponsiveContainer width="100%" height={200}>
        {type === "line" ? (
          <LineChart data={data}>
            <CartesianGrid strokeDasharray="3 3" stroke="rgba(0,0,0,0.1)" />
            <XAxis
              dataKey="index"
              tick={{ fontSize: 10 }}
              tickFormatter={xAxisTickFormatter}
            />
            <YAxis tick={{ fontSize: 10 }} domain={domain} />
            <Tooltip
              contentStyle={{ background: "#fff", border: "1px solid #000" }}
              labelFormatter={(_, payload) =>
                (payload[0]?.payload as ChartData)?.fullTime || ""
              }
            />
            <Line
              type="monotone"
              dataKey={dataKey}
              stroke={color}
              strokeWidth={2}
              dot={{ fill: color, r: 3 }}
              activeDot={{ fill: color, r: 6, stroke: "#fff", strokeWidth: 2 }}
              isAnimationActive={false}
            />
          </LineChart>
        ) : (
          <BarChart data={data}>
            <CartesianGrid strokeDasharray="3 3" stroke="rgba(0,0,0,0.1)" />
            <XAxis
              dataKey="index"
              tick={{ fontSize: 10 }}
              tickFormatter={xAxisTickFormatter}
            />
            <YAxis tick={{ fontSize: 10 }} domain={domain} ticks={ticks} />
            <Tooltip
              contentStyle={{ background: "#fff", border: "1px solid #000" }}
              labelFormatter={(_, payload) =>
                (payload[0]?.payload as ChartData)?.fullTime || ""
              }
              formatter={(value) => [
                formatValue ? formatValue(value as number) : value,
                title,
              ]}
            />
            <Bar dataKey={dataKey} fill={color} isAnimationActive={false} />
          </BarChart>
        )}
      </ResponsiveContainer>
    </div>
  );
}

const SENSOR_REFRESH_INTERVAL = 6000;
const PREDICTION_REFRESH_INTERVAL = 30000;

const outlookConfig = {
  rain_likely: { text: "Rain Likely", icon: faCloudShowersHeavy },
  storm_likely: { text: "Storm Likely", icon: faCloudShowersHeavy },
  cloudy: { text: "Cloudy", icon: faCloudSunRain },
  sunny: { text: "Sunny", icon: faSun },
} as const;

function App() {
  const inputId = useId();
  const [deviceId, setDeviceId] = useState("");
  const [readings, setReadings] = useState<DeviceReading[]>([]);
  const [prediction, setPrediction] = useState<WeatherPrediction | null>(null);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [isPolling, setIsPolling] = useState(false);
  const [progress, setProgress] = useState(0);
  const intervalRef = useRef<number | null>(null);
  const predictionIntervalRef = useRef<number | null>(null);
  const progressIntervalRef = useRef<number | null>(null);

  const fetchDeviceData = useCallback(async (id: string, isInitial = false) => {
    if (!id.trim()) {
      setError("Please enter a device ID");
      return false;
    }

    if (isInitial) {
      setLoading(true);
    }
    setError(null);

    try {
      const response = await fetch(
        `http://127.0.0.1:5050/devices?deviceId=${encodeURIComponent(id)}`,
      );

      if (!response.ok) {
        throw new Error(`HTTP error: ${response.status}`);
      }

      const data: DeviceReading[] = await response.json();
      setReadings(data);
      return true;
    } catch (err) {
      setError(
        err instanceof Error ? err.message : "Failed to fetch device data",
      );
      setReadings([]);
      return false;
    } finally {
      if (isInitial) {
        setLoading(false);
      }
    }
  }, []);

  const fetchPrediction = useCallback(async (id: string) => {
    if (!id.trim()) return;

    try {
      const response = await fetch(
        `http://192.168.1.231:5050/weather-prediction?deviceId=${encodeURIComponent(
          id,
        )}`,
      );

      if (!response.ok) {
        throw new Error(`HTTP error: ${response.status}`);
      }

      const data: WeatherPrediction | null = await response.json();
      setPrediction(data);
    } catch {
      setPrediction(null);
    }
  }, []);

  const startProgressTimer = useCallback(() => {
    if (progressIntervalRef.current) {
      clearInterval(progressIntervalRef.current);
    }

    setProgress(0);
    const startTime = Date.now();

    progressIntervalRef.current = window.setInterval(() => {
      const elapsed = Date.now() - startTime;
      const newProgress = Math.min(
        (elapsed / SENSOR_REFRESH_INTERVAL) * 100,
        100,
      );
      setProgress(newProgress);
    }, 50);
  }, []);

  const handleFetchClick = async () => {
    if (intervalRef.current) {
      clearInterval(intervalRef.current);
      intervalRef.current = null;
    }
    if (predictionIntervalRef.current) {
      clearInterval(predictionIntervalRef.current);
      predictionIntervalRef.current = null;
    }
    if (progressIntervalRef.current) {
      clearInterval(progressIntervalRef.current);
      progressIntervalRef.current = null;
    }

    const success = await fetchDeviceData(deviceId, true);

    if (success) {
      setIsPolling(true);
      startProgressTimer();

      fetchPrediction(deviceId);

      intervalRef.current = window.setInterval(() => {
        fetchDeviceData(deviceId);
        startProgressTimer();
      }, SENSOR_REFRESH_INTERVAL);

      predictionIntervalRef.current = window.setInterval(() => {
        fetchPrediction(deviceId);
      }, PREDICTION_REFRESH_INTERVAL);
    } else {
      setIsPolling(false);
      setProgress(0);
      setPrediction(null);
    }
  };

  useEffect(() => {
    return () => {
      if (intervalRef.current) {
        clearInterval(intervalRef.current);
      }
      if (predictionIntervalRef.current) {
        clearInterval(predictionIntervalRef.current);
      }
      if (progressIntervalRef.current) {
        clearInterval(progressIntervalRef.current);
      }
    };
  }, []);

  const formatDate = (isoString: string) => {
    return new Date(isoString).toLocaleString();
  };

  const formatTime = (isoString: string) => {
    return new Date(isoString).toLocaleTimeString([], {
      hour: "2-digit",
      minute: "2-digit",
      second: "2-digit",
    });
  };

  const chartData: ChartData[] = [...readings]
    .sort(
      (a, b) =>
        new Date(a.enqueuedTime).getTime() - new Date(b.enqueuedTime).getTime(),
    )
    .map((reading, index) => ({
      time: formatTime(reading.enqueuedTime),
      fullTime: formatDate(reading.enqueuedTime),
      index,
      temperature: reading.temperature,
      humidity: reading.humidity,
      pressure: reading.pressure,
      gas: reading.gas,
      rain_amount: reading.rain_amount,
      raining: reading.raining ? 1 : 0,
    }));

  return (
    <div className="container">
      {isPolling && (
        <div className="refresh-indicator">
          <span>Updating...</span>
          <div className="progress-bar">
            <div className="progress-fill" style={{ width: `${progress}%` }} />
          </div>
        </div>
      )}

      <h1>Device Monitor</h1>
      <p className="subtitle">Enter a device ID to view sensor readings</p>

      {error && <div className="error">{error}</div>}

      <div className="form-group">
        <label htmlFor={inputId}>Device ID</label>
        <input
          type="text"
          id={inputId}
          placeholder="Enter device ID..."
          value={deviceId}
          onChange={(e) => setDeviceId(e.target.value)}
          onKeyDown={(e) => e.key === "Enter" && handleFetchClick()}
        />
      </div>

      <button type="button" onClick={handleFetchClick} disabled={loading}>
        {loading ? "Loading..." : isPolling ? "Refresh" : "Fetch Data"}
      </button>

      {readings.length > 0 && (
        <>
          <div className="latest-reading">
            <div className="latest-reading-header">
              <h2>Latest Reading</h2>
              <span className="latest-time">
                {formatDate(readings[0].enqueuedTime)}
              </span>
            </div>
            <div className="latest-grid">
              {sensorConfigs.map((config) => (
                <div key={config.key} className="latest-item">
                  <div
                    className={`latest-icon ${
                      config.getIconClass
                        ? config.getIconClass(readings[0])
                        : config.iconClass
                    }`}
                  >
                    <FontAwesomeIcon
                      icon={
                        config.getIcon
                          ? config.getIcon(readings[0])
                          : config.icon
                      }
                    />
                  </div>
                  <div className="latest-data">
                    <span className="latest-value">
                      {config.formatValue(readings[0])}
                    </span>
                    <span className="latest-label">{config.label}</span>
                  </div>
                </div>
              ))}
            </div>
          </div>

          {prediction && (
            <div className="prediction-section">
              <div className="prediction-header">
                <h2>Forecast (1-2 Hours)</h2>
                <span className="prediction-time">
                  {formatDate(prediction.enqueuedTime)}
                </span>
              </div>
              <div className="prediction-content">
                <div className="prediction-main">
                  <div className={`prediction-icon ${prediction.outlook}`}>
                    <FontAwesomeIcon
                      icon={outlookConfig[prediction.outlook].icon}
                    />
                  </div>
                  <div className="prediction-outlook">
                    <span className="prediction-outlook-text">
                      {outlookConfig[prediction.outlook].text}
                    </span>
                    <span className="prediction-confidence">
                      {Math.round(prediction.confidence * 100)}% confidence
                    </span>
                  </div>
                </div>
                <div className="prediction-details">
                  <div className="prediction-detail">
                    <span className="prediction-label">Rain Chance</span>
                    <span className="prediction-value">
                      {Math.round(prediction.rainProbability * 100)}%
                    </span>
                  </div>
                  <div className="prediction-detail">
                    <span className="prediction-label">Rain in 1-2 Hours</span>
                    <span className="prediction-value">
                      <FontAwesomeIcon
                        icon={prediction.rainIn1To2Hours ? faCloudRain : faSun}
                        className={
                          prediction.rainIn1To2Hours ? "rain-yes" : "rain-no"
                        }
                      />
                      {prediction.rainIn1To2Hours ? " Yes" : " No"}
                    </span>
                  </div>
                </div>
              </div>
            </div>
          )}

          {!prediction && isPolling && (
            <div className="prediction-section prediction-loading">
              <div className="prediction-header">
                <h2>Forecast (1-2 Hours)</h2>
              </div>
              <div className="prediction-content">
                <div className="prediction-main">
                  <div className="prediction-icon cloudy">
                    <FontAwesomeIcon icon={faCircleQuestion} />
                  </div>
                  <div className="prediction-outlook">
                    <span className="prediction-outlook-text">
                      No forecast available
                    </span>
                  </div>
                </div>
              </div>
            </div>
          )}

          <div className="charts-container">
            <div className="charts-grid">
              {chartConfigs.map((config) => (
                <SensorChart
                  key={config.dataKey}
                  config={config}
                  data={chartData}
                />
              ))}
            </div>
          </div>

          <div className="readings-container">
            {readings.map((reading) => (
              <div key={reading.id} className="card">
                <div className="card-header">
                  <span className="card-title">{reading.deviceId}</span>
                  <span className="card-time">
                    {formatDate(reading.enqueuedTime)}
                  </span>
                </div>
                <div className="card-grid">
                  {sensorConfigs.map((config) => (
                    <div key={config.key} className="reading-item">
                      <span className="reading-label">
                        {getShortLabel(config)}
                      </span>
                      <span className="reading-value">
                        {getShortValue(config, reading)}
                      </span>
                    </div>
                  ))}
                </div>
              </div>
            ))}
          </div>
        </>
      )}

      {readings.length === 0 && !loading && !error && (
        <div className="info">
          Enter a device ID and click "Fetch Data" to view sensor readings.
        </div>
      )}
    </div>
  );
}

export default App;
