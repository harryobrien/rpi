use std::io::Read;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use tiny_http::{Header, Method, Response, Server};

use crate::wifi::{self, AP_IP, WifiNetwork};

const PORTAL_HTML: &str = include_str!("portal.html");
const CONNECTING_HTML: &str = include_str!("connecting.html");

const HTTP_PORT: u16 = 80;

#[derive(Debug, Clone)]
pub struct WifiCredentials {
    pub ssid: String,
    pub password: String,
}

pub struct CaptivePortal {
    shutdown: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl CaptivePortal {
    pub fn start() -> Result<(Self, Receiver<WifiCredentials>), String> {
        let shutdown = Arc::new(AtomicBool::new(false));
        let shutdown_clone = shutdown.clone();
        let (tx, rx) = mpsc::channel();

        let server = Server::http(format!("0.0.0.0:{}", HTTP_PORT))
            .map_err(|e| format!("Failed to start HTTP server on port {}: {}", HTTP_PORT, e))?;

        let thread = thread::spawn(move || {
            run_server(server, shutdown_clone, tx);
        });

        Ok((
            CaptivePortal {
                shutdown,
                thread: Some(thread),
            },
            rx,
        ))
    }

    pub fn stop(&mut self) {
        self.shutdown.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl Drop for CaptivePortal {
    fn drop(&mut self) {
        self.stop();
    }
}

fn run_server(server: Server, shutdown: Arc<AtomicBool>, tx: Sender<WifiCredentials>) {
    while !shutdown.load(Ordering::Relaxed) {
        let mut request = match server.recv_timeout(Duration::from_millis(100)) {
            Ok(Some(req)) => req,
            Ok(None) => continue,
            Err(_) => break,
        };

        match (request.method(), request.url()) {
            (Method::Get, "/") => {
                let html = build_portal_page(None);
                let response = Response::from_string(html).with_header(content_type_html());
                let _ = request.respond(response);
            }

            (Method::Get, "/generate_204")
            | (Method::Get, "/hotspot-detect.html")
            | (Method::Get, "/connecttest.txt")
            | (Method::Get, "/ncsi.txt")
            | (Method::Get, "/success.txt") => {
                let response = Response::from_string("")
                    .with_status_code(302)
                    .with_header(location_header());
                let _ = request.respond(response);
            }

            (Method::Post, "/connect") => {
                let mut body = String::new();
                let reader = request.as_reader();
                let read_result = reader.take(4096).read_to_string(&mut body);

                let response = if read_result.is_ok() {
                    if let Some(creds) = parse_form_data(&body) {
                        if !creds.ssid.is_empty() {
                            let _ = tx.send(creds);
                            Response::from_string(CONNECTING_HTML).with_header(content_type_html())
                        } else {
                            let html = build_portal_page(Some("Please select a network"));
                            Response::from_string(html).with_header(content_type_html())
                        }
                    } else {
                        let html = build_portal_page(Some("Invalid form data"));
                        Response::from_string(html).with_header(content_type_html())
                    }
                } else {
                    let html = build_portal_page(Some("Failed to read form data"));
                    Response::from_string(html).with_header(content_type_html())
                };
                let _ = request.respond(response);
            }

            (Method::Get, "/favicon.ico") => {
                let response = Response::from_string("").with_status_code(204);
                let _ = request.respond(response);
            }

            _ => {
                let response = Response::from_string("")
                    .with_status_code(302)
                    .with_header(location_header());
                let _ = request.respond(response);
            }
        }
    }
}

fn build_portal_page(error: Option<&str>) -> String {
    let networks = wifi::list_available_networks().unwrap_or_default();

    let network_options = build_network_options(&networks);

    let error_html = match error {
        Some(msg) => format!(r#"<div class="error">{}</div>"#, html_escape(msg)),
        None => String::new(),
    };

    PORTAL_HTML
        .replace("{{NETWORK_OPTIONS}}", &network_options)
        .replace("{{ERROR_MESSAGE}}", &error_html)
}

fn build_network_options(networks: &[WifiNetwork]) -> String {
    if networks.is_empty() {
        return r#"<option value="">No networks found</option>"#.to_string();
    }

    let mut html = String::new();
    for network in networks {
        let signal_bars = match network.signal {
            0..=25 => "~",
            26..=50 => "~~",
            51..=75 => "~~~",
            _ => "~~~~",
        };
        let security_icon = if network.security.is_empty() || network.security == "--" {
            ""
        } else {
            " [secured]"
        };

        html.push_str(&format!(
            r#"<option value="{}">{} {} {}</option>"#,
            html_escape(&network.ssid),
            html_escape(&network.ssid),
            signal_bars,
            security_icon
        ));
    }
    html
}

fn content_type_html() -> Header {
    Header::from_bytes("Content-Type", "text/html; charset=utf-8").unwrap()
}

fn location_header() -> Header {
    Header::from_bytes("Location", format!("http://{}/", AP_IP)).unwrap()
}

fn parse_form_data(body: &str) -> Option<WifiCredentials> {
    let mut ssid = None;
    let mut password = String::new();

    for pair in body.split('&') {
        let mut parts = pair.splitn(2, '=');
        let key = parts.next()?;
        let value = parts.next().unwrap_or("");
        let decoded = url_decode(value);

        match key {
            "ssid" => {
                if !decoded.is_empty() {
                    ssid = Some(decoded);
                }
            }
            "ssid_manual" => {
                if ssid.is_none() && !decoded.is_empty() {
                    ssid = Some(decoded);
                }
            }
            "password" => {
                password = decoded;
            }
            _ => {}
        }
    }

    Some(WifiCredentials {
        ssid: ssid?,
        password,
    })
}

fn url_decode(input: &str) -> String {
    let mut result = String::with_capacity(input.len());
    let mut chars = input.chars().peekable();

    while let Some(c) = chars.next() {
        match c {
            '+' => result.push(' '),
            '%' => {
                let hex: String = chars.by_ref().take(2).collect();
                if let Ok(byte) = u8::from_str_radix(&hex, 16) {
                    result.push(byte as char);
                } else {
                    result.push('%');
                    result.push_str(&hex);
                }
            }
            _ => result.push(c),
        }
    }

    result
}

fn html_escape(input: &str) -> String {
    input
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#x27;")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_url_decode() {
        assert_eq!(url_decode("hello+world"), "hello world");
        assert_eq!(url_decode("test%40example"), "test@example");
        assert_eq!(url_decode("a%20b%20c"), "a b c");
    }

    #[test]
    fn test_html_escape() {
        assert_eq!(html_escape("<script>"), "&lt;script&gt;");
        assert_eq!(html_escape("a & b"), "a &amp; b");
    }

    #[test]
    fn test_parse_form_data() {
        let body = "ssid=MyNetwork&password=secret123";
        let creds = parse_form_data(body).unwrap();
        assert_eq!(creds.ssid, "MyNetwork");
        assert_eq!(creds.password, "secret123");
    }
}
