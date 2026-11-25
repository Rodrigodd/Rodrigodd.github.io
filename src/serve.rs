//! Development server: serves the built site, rebuilds it when a source file
//! changes, and reloads open pages after each rebuild.

use std::net::{IpAddr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use anyhow::Result;
use notify::{RecursiveMode, Watcher};
use tiny_http::{Header, Request, Response, Server};
use tungstenite::protocol::Role;
use tungstenite::{Message, WebSocket};

use crate::build::{self, BuildOptions};
use crate::diagnostic::MessageFormat;

const WATCHED: &[&str] = &["posts", "pages", "templates", "sass", "static", "site.toml"];

/// Listens on a WebSocket and reloads the page when the site is rebuilt.
///
/// The server sends the site version on connect and after each rebuild. If the
/// connection is lost (e.g. the server restarted), the script keeps trying to
/// reconnect, and reloads the page once it succeeds.
const RELOAD_SCRIPT: &str = r#"<script>
// Connect only after the page has loaded, to not delay its load event.
window.addEventListener("load", () => {
  let version = null;
  let lost = false;
  const connect = () => {
    const ws = new WebSocket(`ws://${location.host}/__reload`);
    ws.onmessage = (e) => {
      if (lost || (version !== null && e.data !== version)) location.reload();
      version = e.data;
    };
    ws.onclose = () => {
      lost = version !== null;
      setTimeout(connect, 1000);
    };
  };
  connect();
});
</script>"#;

/// The number of times the site was rebuilt, and a way to wait for the next one.
#[derive(Default)]
struct Version {
    value: Mutex<u64>,
    changed: Condvar,
}

impl Version {
    fn get(&self) -> u64 {
        *self.value.lock().unwrap()
    }

    fn increment(&self) {
        *self.value.lock().unwrap() += 1;
        self.changed.notify_all();
    }

    /// Block until the version is different from `seen`, and return it.
    fn wait_change(&self, seen: u64) -> u64 {
        let guard = self.value.lock().unwrap();
        *self.changed.wait_while(guard, |v| *v == seen).unwrap()
    }
}

fn rebuild(root: &Path, out: &Path, format: MessageFormat, version: &Version) {
    let options = BuildOptions {
        root,
        out,
        dev_script: Some(RELOAD_SCRIPT),
    };
    match build::build(&options) {
        Ok(output) => {
            for d in &output.diagnostics {
                d.emit(format);
            }
            match output.diagnostics.len() {
                0 => println!("site rebuilt"),
                1 => println!("site rebuilt (1 warning)"),
                n => println!("site rebuilt ({n} warnings)"),
            }
        }
        Err(e) => eprintln!("build failed: {e:?}"),
    }
    version.increment();
}

/// Serve the site on each of the `addrs`, printing build warnings in `format`.
pub fn serve(
    root: &Path,
    out: &Path,
    addrs: &[IpAddr],
    port: u16,
    format: MessageFormat,
) -> Result<()> {
    // Bind every address first, so that an error is reported before building.
    let servers = addrs
        .iter()
        .map(|&ip| {
            let addr = SocketAddr::new(ip, port);
            Server::http(addr).map_err(|e| anyhow::anyhow!("binding {addr}: {e}"))
        })
        .collect::<Result<Vec<_>>>()?;
    let version = Arc::new(Version::default());
    rebuild(root, out, format, &version);

    let (tx, rx) = std::sync::mpsc::channel();
    let mut watcher = notify::recommended_watcher(tx)?;
    for path in WATCHED {
        let path = root.join(path);
        if path.exists() {
            watcher.watch(&path, RecursiveMode::Recursive)?;
        }
    }
    {
        let (root, out, version) = (root.to_path_buf(), out.to_path_buf(), version.clone());
        std::thread::spawn(move || {
            // Opening or reading a file is not a change.
            let is_change =
                |e: &notify::Result<notify::Event>| e.as_ref().is_ok_and(|e| !e.kind.is_access());
            while let Ok(event) = rx.recv() {
                if !is_change(&event) {
                    continue;
                }
                // Wait for a burst of events (e.g. an editor saving) to end.
                while rx.recv_timeout(Duration::from_millis(100)).is_ok() {}
                rebuild(&root, &out, format, &version);
            }
        });
    }

    for server in &servers {
        println!("serving on http://{}", server.server_addr());
    }
    std::thread::scope(|scope| {
        for server in &servers {
            scope.spawn(|| handle_requests(server, out, &version));
        }
    });
    Ok(())
}

fn handle_requests(server: &Server, out: &Path, version: &Arc<Version>) {
    for request in server.incoming_requests() {
        let url = request
            .url()
            .split(['?', '#'])
            .next()
            .unwrap_or("/")
            .to_string();
        if url == "/__reload" {
            let version = version.clone();
            std::thread::spawn(move || notify_reloads(request, &version));
            continue;
        }
        let response = match resolve(out, &url) {
            Some(path) => file_response(&path, 200),
            None => file_response(&out.join("404.html"), 404),
        };
        let _ = request.respond(response);
    }
}

/// Upgrade `request` to a WebSocket, and send the site version through it on
/// connect and after every rebuild, until the client disconnects.
fn notify_reloads(request: Request, version: &Version) {
    let key = request
        .headers()
        .iter()
        .find(|h| h.field.equiv("Sec-WebSocket-Key"))
        .map(|h| h.value.as_bytes().to_vec());
    let Some(key) = key else {
        let _ =
            request.respond(Response::from_string("expected a WebSocket").with_status_code(400));
        return;
    };
    let accept = tungstenite::handshake::derive_accept_key(&key);
    let response = Response::empty(101)
        .with_header(Header::from_bytes("Sec-WebSocket-Accept", accept).unwrap());
    let stream = request.upgrade("websocket", response);
    let mut ws = WebSocket::from_raw_socket(stream, Role::Server, None);

    // The client never sends anything, so a closed connection is only noticed
    // when a send fails, after the next rebuild.
    let mut seen = version.get();
    while ws.send(Message::text(seen.to_string())).is_ok() {
        seen = version.wait_change(seen);
    }
}

fn resolve(out: &Path, url: &str) -> Option<PathBuf> {
    let rel = percent_decode(url.trim_start_matches('/'));
    if rel.split('/').any(|c| c == "..") {
        return None;
    }
    let mut path = out.join(rel);
    if path.is_dir() {
        path.push("index.html");
    }
    path.is_file().then_some(path)
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && let Some(b) = s
                .get(i + 1..i + 3)
                .and_then(|h| u8::from_str_radix(h, 16).ok())
        {
            out.push(b);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn file_response(path: &Path, status: u16) -> tiny_http::ResponseBox {
    let Ok(data) = std::fs::read(path) else {
        return Response::from_string("not found")
            .with_status_code(404)
            .boxed();
    };
    let content_type = match path.extension().and_then(|e| e.to_str()) {
        Some("html") => "text/html; charset=utf-8",
        Some("css") => "text/css",
        Some("js") => "text/javascript",
        Some("xml") => "application/xml",
        Some("svg") => "image/svg+xml",
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("ico") => "image/x-icon",
        _ => "application/octet-stream",
    };
    Response::from_data(data)
        .with_status_code(status)
        .with_header(Header::from_bytes("Content-Type", content_type).unwrap())
        .boxed()
}
