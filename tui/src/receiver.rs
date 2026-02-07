use std::time::Instant;

use btleplug::api::{Central, CentralEvent, Manager as _, Peripheral as _, ScanFilter};
use btleplug::platform::{Adapter, Manager, Peripheral};
use futures::StreamExt;
use tokio::sync::broadcast::{self, Sender};

use crate::SensorData;

const BLE_DEVICE_NAME: &str = "DSD TECH";

pub fn spawn_receiver() -> Sender<SensorData> {
    let (tx, _) = broadcast::channel::<SensorData>(16);

    let tx_clone = tx.clone();
    tokio::spawn(async move {
        let _ = run_ble_receiver(tx_clone).await;
    });

    tx
}

async fn run_ble_receiver(
    tx: Sender<SensorData>,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let manager = Manager::new().await?;
    let adapters = manager.adapters().await?;
    let adapter = adapters
        .into_iter()
        .next()
        .ok_or("No Bluetooth adapters found")?;

    loop {
        if let Err(_e) = connect_and_receive(&adapter, &tx).await {
            tokio::time::sleep(std::time::Duration::from_secs(5)).await;
        }
    }
}

async fn connect_and_receive(
    adapter: &Adapter,
    tx: &Sender<SensorData>,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let peripheral = find_device(adapter).await?;

    let result = connect_and_receive_inner(&peripheral, tx).await;

    let _ = peripheral.disconnect().await;

    result
}

async fn connect_and_receive_inner(
    peripheral: &Peripheral,
    tx: &Sender<SensorData>,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    peripheral
        .connect()
        .await
        .map_err(|e| format!("Failed to connect: {}", e))?;
    peripheral
        .discover_services()
        .await
        .map_err(|e| format!("Failed to discover services: {}", e))?;

    let characteristics = peripheral.characteristics();

    let notify_char = characteristics
        .iter()
        .find(|c| c.properties.contains(btleplug::api::CharPropFlags::NOTIFY))
        .ok_or("No notify characteristic found")?;

    peripheral
        .subscribe(notify_char)
        .await
        .map_err(|e| format!("Failed to subscribe to notifications: {}", e))?;

    let mut notification_stream = peripheral.notifications().await?;
    let mut buffer = String::new();

    while let Some(notification) = notification_stream.next().await {
        if let Ok(data_str) = std::str::from_utf8(&notification.value) {
            buffer.push_str(data_str);

            while let Some(line_end) = buffer.find('\n') {
                let line = buffer[..line_end].trim().to_string();
                buffer = buffer[line_end + 1..].to_string();

                if let Some(sensor_data) = parse_sensor_data(&line) {
                    let _ = tx.send(sensor_data);
                }
            }

            if buffer.matches(',').count() >= 5 {
                let line = buffer.trim().to_string();
                if let Some(sensor_data) = parse_sensor_data(&line) {
                    let _ = tx.send(sensor_data);
                    buffer.clear();
                }
            }
        }
    }

    Ok(())
}

async fn find_device(
    adapter: &Adapter,
) -> Result<Peripheral, Box<dyn std::error::Error + Send + Sync>> {
    let mut events = adapter.events().await?;

    let _ = adapter.stop_scan().await;

    adapter
        .start_scan(ScanFilter::default())
        .await
        .map_err(|e| format!("Failed to start BLE scan: {}", e))?;

    for peripheral in adapter.peripherals().await? {
        if let Some(props) = peripheral.properties().await? {
            let name = props.local_name.as_deref().unwrap_or("");
            if name.contains(BLE_DEVICE_NAME) {
                adapter.stop_scan().await?;
                return Ok(peripheral);
            }
        }
    }

    let timeout = tokio::time::sleep(std::time::Duration::from_secs(30));
    tokio::pin!(timeout);

    loop {
        tokio::select! {
            Some(event) = events.next() => {
                if let CentralEvent::DeviceDiscovered(id) = event
                    && let Ok(peripheral) = adapter.peripheral(&id).await
                        && let Ok(Some(props)) = peripheral.properties().await {
                            let name = props.local_name.as_deref().unwrap_or("");
                            if name.contains(BLE_DEVICE_NAME) {
                                adapter.stop_scan().await?;
                                return Ok(peripheral);
                            }
                        }
            }
            _ = &mut timeout => {
                adapter.stop_scan().await?;
                return Err(format!("Timeout: '{}' device not found", BLE_DEVICE_NAME).into());
            }
        }
    }
}

fn parse_sensor_data(line: &str) -> Option<SensorData> {
    let parts: Vec<&str> = line.split(',').collect();
    if parts.len() < 6 {
        return None;
    }

    let temperature = parts[0].trim().parse::<f32>().ok()?;
    let humidity = parts[1].trim().parse::<f32>().ok()?;
    let pressure = parts[2].trim().parse::<f32>().ok()?;
    let gas = parts[3].trim().parse::<i32>().ok()?;
    let rain_amount = parts[4].trim().parse::<i32>().ok()?;
    let raining = parts[5].trim().parse::<u8>().ok()? != 0;

    Some(SensorData {
        temperature,
        humidity,
        pressure,
        gas,
        rain_amount,
        raining,
        timestamp: Instant::now(),
    })
}
