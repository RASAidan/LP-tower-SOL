//! Minimal local-only read view: current pool/guard state, the tail of
//! the calibration log, and a Stop button that just writes the STOP file
//! the main loop already checks every cycle. Nothing here builds or sends
//! a transaction — this is a window onto state_files/calibration_log,
//! not a new control path.

use serde::Serialize;
use std::io::Read;
use std::path::{Path, PathBuf};

const PAGE: &str = include_str!("dashboard.html");

#[derive(Serialize)]
struct StatusResponse {
    stopped: bool,
    recent_actions: Vec<serde_json::Value>,
}

fn tail_jsonl(path: &Path, max_lines: usize) -> Vec<serde_json::Value> {
    let Ok(text) = std::fs::read_to_string(path) else {
        return vec![];
    };
    text.lines()
        .rev()
        .take(max_lines)
        .filter_map(|line| serde_json::from_str(line).ok())
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect()
}

fn handle(request: tiny_http::Request, state_dir: &Path) {
    let method = request.method().clone();
    let url = request.url().to_string();
    match (method, url.as_str()) {
        (tiny_http::Method::Get, "/") => {
            let response = tiny_http::Response::from_string(PAGE)
                .with_header(header("Content-Type", "text/html; charset=utf-8"));
            let _ = request.respond(response);
        }
        (tiny_http::Method::Get, "/api/status") => {
            let status = StatusResponse {
                stopped: crate::state_files::stop_requested(state_dir),
                recent_actions: tail_jsonl(&state_dir.join("calibration.jsonl"), 50),
            };
            let body = serde_json::to_string(&status).unwrap_or_else(|_| "{}".into());
            let response = tiny_http::Response::from_string(body)
                .with_header(header("Content-Type", "application/json"));
            let _ = request.respond(response);
        }
        (tiny_http::Method::Post, "/api/stop") => {
            let _ = std::fs::write(state_dir.join("STOP"), b"stopped from dashboard");
            let response = tiny_http::Response::from_string("{\"ok\":true}")
                .with_header(header("Content-Type", "application/json"));
            let _ = request.respond(response);
        }
        _ => {
            let response = tiny_http::Response::from_string("not found").with_status_code(404);
            let _ = request.respond(response);
        }
    }
}

fn header(name: &str, value: &str) -> tiny_http::Header {
    tiny_http::Header::from_bytes(name.as_bytes(), value.as_bytes()).unwrap()
}

/// Starts the dashboard on a background thread. Failing to bind the port
/// (e.g. already in use) is logged, not fatal — the main dry-run loop
/// doesn't depend on the dashboard to function.
pub fn spawn(port: u16, state_dir: PathBuf) {
    std::thread::spawn(move || {
        let server = match tiny_http::Server::http(format!("127.0.0.1:{port}")) {
            Ok(server) => server,
            Err(err) => {
                eprintln!("dashboard: failed to bind port {port}: {err}");
                return;
            }
        };
        for request in server.incoming_requests() {
            let mut request = request;
            // Drain any request body so keep-alive connections behave; no
            // endpoint here reads a body, but leaving it unread can stall
            // the next request on some clients.
            let mut discard = Vec::new();
            let _ = request.as_reader().read_to_end(&mut discard);
            handle(request, &state_dir);
        }
    });
}
