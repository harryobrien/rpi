use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use base64::{Engine, prelude::BASE64_STANDARD};
use hmac::{Hmac, Mac};
use rumqttc::{
    AsyncClient, Event, EventLoop, MqttOptions, Packet, QoS, TlsConfiguration, Transport,
};
use sha2::Sha256;
use tokio::sync::broadcast;
use tokio::task::JoinHandle;

use crate::SensorData;
use crate::config::AzureConfig;
use crate::weather_ai::WeatherPrediction;

type HmacSha256 = Hmac<Sha256>;

const TOKEN_VALIDITY_SECS: u64 = 3600;
const TOKEN_REFRESH_THRESHOLD: Duration = Duration::from_secs(300);

fn generate_sas_token(
    hostname: &str,
    device_id: &str,
    device_key: &str,
    expiry_secs: u64,
) -> String {
    let resource_uri = format!("{}/devices/{}", hostname, device_id);
    let encoded_uri = urlencoding::encode(&resource_uri);

    let expiry = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs()
        + expiry_secs;

    let to_sign = format!("{}\n{}", encoded_uri, expiry);

    let key_bytes = BASE64_STANDARD.decode(device_key).unwrap();
    let mut mac = HmacSha256::new_from_slice(&key_bytes).unwrap();
    mac.update(to_sign.as_bytes());
    let signature = BASE64_STANDARD.encode(mac.finalize().into_bytes());
    let encoded_signature = urlencoding::encode(&signature);

    format!(
        "SharedAccessSignature sr={}&sig={}&se={}",
        encoded_uri, encoded_signature, expiry
    )
}

struct MqttConnection {
    client: AsyncClient,
    eventloop_handle: JoinHandle<()>,
    token_created_at: Instant,
}

impl MqttConnection {
    fn needs_refresh(&self) -> bool {
        let token_age = self.token_created_at.elapsed();
        let token_validity = Duration::from_secs(TOKEN_VALIDITY_SECS);
        token_age + TOKEN_REFRESH_THRESHOLD >= token_validity
    }
}

async fn create_connection(config: &AzureConfig) -> Result<(MqttConnection, String), String> {
    let sas_token = generate_sas_token(
        &config.hostname,
        &config.device_id,
        &config.device_key,
        TOKEN_VALIDITY_SECS,
    );
    let token_created_at = Instant::now();

    let mut mqtt_options = MqttOptions::new(&config.device_id, &config.hostname, 8883);
    mqtt_options.set_credentials(
        format!(
            "{}/{}/?api-version=2021-04-12",
            config.hostname, config.device_id
        ),
        sas_token,
    );
    mqtt_options.set_keep_alive(Duration::from_secs(30));

    let tls_config = TlsConfiguration::default();
    mqtt_options.set_transport(Transport::tls_with_config(tls_config));

    let (client, mut eventloop) = AsyncClient::new(mqtt_options, 10);

    wait_for_connection(&mut eventloop).await?;

    let eventloop_handle = tokio::spawn(async move {
        loop {
            if eventloop.poll().await.is_err() {
                break;
            }
        }
    });

    let publish_topic = format!("devices/{}/messages/events/", config.device_id);

    Ok((
        MqttConnection {
            client,
            eventloop_handle,
            token_created_at,
        },
        publish_topic,
    ))
}

async fn wait_for_connection(eventloop: &mut EventLoop) -> Result<(), String> {
    for _ in 0..10 {
        match eventloop.poll().await {
            Ok(Event::Incoming(Packet::ConnAck(ack))) => {
                if ack.code == rumqttc::ConnectReturnCode::Success {
                    return Ok(());
                } else {
                    return Err(format!("Azure IoT Hub connection rejected: {:?}", ack.code));
                }
            }
            Ok(_) => continue,
            Err(e) => {
                return Err(format!("Azure IoT Hub connection failed: {}", e));
            }
        }
    }
    Err("Azure IoT Hub connection timed out".to_string())
}

pub async fn connect_and_send(
    config: AzureConfig,
    mut sensor_rx: broadcast::Receiver<SensorData>,
    mut prediction_rx: broadcast::Receiver<WeatherPrediction>,
) -> Result<(), String> {
    let (mut connection, publish_topic) = create_connection(&config).await?;

    tokio::spawn(async move {
        loop {
            tokio::select! {
                sensor_result = sensor_rx.recv() => {
                    match sensor_result {
                        Ok(data) => {
                            if connection.needs_refresh()
                                && let Some(new_conn) = refresh_connection(&config, &mut connection).await {
                                    connection = new_conn;
                                }

                            let payload = serde_json::json!({
                                "type": "sensor_data",
                                "temperature": data.temperature,
                                "humidity": data.humidity,
                                "pressure": data.pressure,
                                "gas": data.gas,
                                "raining": data.raining,
                                "rain_amount": data.rain_amount,
                                "timestamp": chrono::Utc::now().to_rfc3339(),
                            });

                            publish(&connection.client, &publish_topic, payload).await;
                        }
                        Err(broadcast::error::RecvError::Lagged(_)) => {}
                        Err(broadcast::error::RecvError::Closed) => {
                            break;
                        }
                    }
                }
                prediction_result = prediction_rx.recv() => {
                    match prediction_result {
                        Ok(prediction) => {
                            if connection.needs_refresh()
                                && let Some(new_conn) = refresh_connection(&config, &mut connection).await {
                                    connection = new_conn;
                                }

                            let payload = serde_json::json!({
                                "type": "weather_prediction",
                                "rainProbability": prediction.rain_probability,
                                "rainIn1To2Hours": prediction.rain_in_1_2_hours,
                                "outlook": prediction.outlook,
                                "confidence": prediction.confidence,
                                "timestamp": chrono::Utc::now().to_rfc3339(),
                            });

                            publish(&connection.client, &publish_topic, payload).await;
                        }
                        Err(broadcast::error::RecvError::Lagged(_)) => {}
                        Err(broadcast::error::RecvError::Closed) => {
                            // Prediction channel closed, continue with sensor data only
                        }
                    }
                }
            }
        }

        connection.eventloop_handle.abort();
    });

    Ok(())
}

async fn refresh_connection(
    config: &AzureConfig,
    connection: &mut MqttConnection,
) -> Option<MqttConnection> {
    connection.eventloop_handle.abort();

    match create_connection(config).await {
        Ok((new_conn, _)) => Some(new_conn),
        Err(_) => None,
    }
}

async fn publish(client: &AsyncClient, topic: &str, payload: serde_json::Value) {
    let payload_str = payload.to_string();
    let _ = client
        .publish(topic, QoS::AtLeastOnce, false, payload_str)
        .await;
}
