use std::process::Command;

pub const AP_SSID: &str = "AtmoStation-Setup";
pub const AP_IP: &str = "192.168.4.1";
pub const AP_CONNECTION_NAME: &str = "AtmoStation-AP";

pub type WifiResult<T> = Result<T, WifiError>;

#[derive(Debug)]
pub enum WifiError {
    Command(String),
    Connection(String),
    AccessPoint(String),
}

impl std::fmt::Display for WifiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            WifiError::Command(msg) => write!(f, "Command failed: {}", msg),
            WifiError::Connection(msg) => write!(f, "Connection failed: {}", msg),
            WifiError::AccessPoint(msg) => write!(f, "Access point failed: {}", msg),
        }
    }
}

impl std::error::Error for WifiError {}

#[derive(Debug, Clone)]
pub struct WifiNetwork {
    pub ssid: String,
    pub signal: u8,
    pub security: String,
}

pub fn check_connection() -> WifiResult<bool> {
    let output = Command::new("nmcli")
        .args(["-t", "-f", "TYPE,STATE,CONNECTION", "device"])
        .output()
        .map_err(|e| WifiError::Command(e.to_string()))?;

    let stdout = String::from_utf8_lossy(&output.stdout);

    for line in stdout.lines() {
        let parts: Vec<&str> = line.split(':').collect();
        if parts.len() >= 3 {
            let device_type = parts[0];
            let state = parts[1];
            let connection = parts[2];

            if device_type == "wifi" && state == "connected" {
                if connection == AP_CONNECTION_NAME {
                    continue;
                }
                return Ok(true);
            }
        }
    }

    Ok(false)
}

#[allow(dead_code)]
pub fn get_current_ssid() -> WifiResult<Option<String>> {
    let output = Command::new("nmcli")
        .args([
            "-t",
            "-f",
            "NAME,TYPE,DEVICE",
            "connection",
            "show",
            "--active",
        ])
        .output()
        .map_err(|e| WifiError::Command(e.to_string()))?;

    let stdout = String::from_utf8_lossy(&output.stdout);

    for line in stdout.lines() {
        let parts: Vec<&str> = line.split(':').collect();
        if parts.len() >= 2 && parts[1] == "802-11-wireless" {
            return Ok(Some(parts[0].to_string()));
        }
    }

    Ok(None)
}

pub fn list_available_networks() -> WifiResult<Vec<WifiNetwork>> {
    let _ = Command::new("nmcli")
        .args(["device", "wifi", "rescan"])
        .output();

    std::thread::sleep(std::time::Duration::from_millis(500));

    let output = Command::new("nmcli")
        .args(["-t", "-f", "SSID,SIGNAL,SECURITY", "device", "wifi", "list"])
        .output()
        .map_err(|e| WifiError::Command(e.to_string()))?;

    let stdout = String::from_utf8_lossy(&output.stdout);
    let mut networks = Vec::new();
    let mut seen_ssids = std::collections::HashSet::new();

    for line in stdout.lines() {
        let parts: Vec<&str> = line.split(':').collect();
        if parts.len() >= 3 {
            let ssid = parts[0].to_string();
            if ssid.is_empty() || seen_ssids.contains(&ssid) {
                continue;
            }
            seen_ssids.insert(ssid.clone());

            let signal = parts[1].parse().unwrap_or(0);
            let security = parts[2].to_string();

            networks.push(WifiNetwork {
                ssid,
                signal,
                security,
            });
        }
    }

    networks.sort_by(|a, b| b.signal.cmp(&a.signal));

    Ok(networks)
}

pub fn start_access_point() -> WifiResult<()> {
    let exists = Command::new("nmcli")
        .args(["connection", "show", AP_CONNECTION_NAME])
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false);

    if exists {
        let _ = Command::new("nmcli")
            .args(["connection", "delete", AP_CONNECTION_NAME])
            .output();
    }

    let output = Command::new("nmcli")
        .args([
            "connection",
            "add",
            "type",
            "wifi",
            "ifname",
            "wlan0",
            "con-name",
            AP_CONNECTION_NAME,
            "autoconnect",
            "no",
            "ssid",
            AP_SSID,
            "mode",
            "ap",
            "ipv4.method",
            "shared",
            "ipv4.addresses",
            &format!("{}/24", AP_IP),
        ])
        .output()
        .map_err(|e| WifiError::Command(e.to_string()))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(WifiError::AccessPoint(format!(
            "Failed to create AP connection: {}",
            stderr
        )));
    }

    let output = Command::new("nmcli")
        .args(["connection", "up", AP_CONNECTION_NAME])
        .output()
        .map_err(|e| WifiError::Command(e.to_string()))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(WifiError::AccessPoint(format!(
            "Failed to activate AP: {}",
            stderr
        )));
    }

    Ok(())
}

pub fn stop_access_point() -> WifiResult<()> {
    let output = Command::new("nmcli")
        .args(["connection", "down", AP_CONNECTION_NAME])
        .output()
        .map_err(|e| WifiError::Command(e.to_string()))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        if !stderr.contains("not active") {
            return Err(WifiError::AccessPoint(format!(
                "Failed to stop AP: {}",
                stderr
            )));
        }
    }

    Ok(())
}

pub fn connect_to_network(ssid: &str, password: &str) -> WifiResult<bool> {
    let _ = stop_access_point();

    std::thread::sleep(std::time::Duration::from_millis(500));

    let mut args = vec!["device", "wifi", "connect", ssid];

    if !password.is_empty() {
        args.push("password");
        args.push(password);
    }

    let output = Command::new("nmcli")
        .args(&args)
        .output()
        .map_err(|e| WifiError::Command(e.to_string()))?;

    if output.status.success() {
        std::thread::sleep(std::time::Duration::from_secs(2));
        return check_connection();
    }

    let stderr = String::from_utf8_lossy(&output.stderr);
    Err(WifiError::Connection(stderr.to_string()))
}

pub fn cleanup_access_point() -> WifiResult<()> {
    let _ = Command::new("nmcli")
        .args(["connection", "delete", AP_CONNECTION_NAME])
        .output();
    Ok(())
}
