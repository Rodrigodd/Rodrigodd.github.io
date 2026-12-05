//! Development server: serves the built site, rebuilds it when a source file
//! changes, and reloads open pages after each rebuild.

use std::net::{IpAddr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, RwLock};
use std::time::Duration;

use anyhow::{Result, bail};
use notify::{RecursiveMode, Watcher};
use tiny_http::{Header, Request, Response, Server};
use tungstenite::protocol::Role;
use tungstenite::{Message, WebSocket};

use crate::build::{self, BuildOptions};
use crate::diagnostic::MessageFormat;

const WATCHED: &[&str] = &["posts", "pages", "templates", "sass", "static", "site.toml"];

/// Listens on a WebSocket and reloads the page when the site is rebuilt.
///
/// `{version}` is replaced by the version of the build the page is part of. The
/// server sends its current version on connect and after each rebuild, and the
/// page reloads when it differs, so a rebuild that finishes before the
/// connection is made is not missed. If the connection is lost (e.g. the server
/// restarted), the script keeps trying to reconnect, and reloads the page once
/// it succeeds.
const RELOAD_SCRIPT: &str = r#"<script>
// Connect only after the page has loaded, to not delay its load event.
window.addEventListener("load", () => {
  const version = "{version}";
  let lost = false;
  const connect = () => {
    const ws = new WebSocket(`ws://${location.host}/__reload`);
    ws.onmessage = (e) => {
      if (lost || e.data !== version) location.reload();
    };
    ws.onclose = () => {
      lost = true;
      setTimeout(connect, 1000);
    };
  };
  connect();
});
</script>"#;

fn reload_script(version: u64) -> String {
    RELOAD_SCRIPT.replace("{version}", &version.to_string())
}

/// The number of times the site was successfully built, and a way to wait for
/// the next one.
#[derive(Default)]
struct Version {
    value: Mutex<u64>,
    changed: Condvar,
}

impl Version {
    fn get(&self) -> u64 {
        *self.value.lock().unwrap()
    }

    fn set(&self, value: u64) {
        *self.value.lock().unwrap() = value;
        self.changed.notify_all();
    }

    /// Block until the version is different from `seen`, and return it.
    fn wait_change(&self, seen: u64) -> u64 {
        let guard = self.value.lock().unwrap();
        *self.changed.wait_while(guard, |v| *v == seen).unwrap()
    }
}

/// State shared between the rebuild thread and the request handlers.
struct Site {
    out: PathBuf,
    version: Version,
    /// Held for writing while `out` is being replaced by a new build, so that
    /// no request sees a partially written site.
    swap: RwLock<()>,
    /// The site URL of the current build (see [`with_request_origin`]).
    url: RwLock<String>,
    /// Whether to minify the generated CSS.
    minify: bool,
}

/// Build the site into a temporary directory and, if it succeeds, replace
/// `out` with it and bump the version, which reloads open pages. On failure the
/// previous build keeps being served.
fn rebuild(root: &Path, site: &Site, format: MessageFormat) {
    let now = || chrono::Local::now().format("%Y-%m-%d %H:%M:%S");
    let mut tmp = site.out.clone().into_os_string();
    tmp.push(".tmp");
    let tmp = PathBuf::from(tmp);

    let next = site.version.get() + 1;
    let script = reload_script(next);
    let options = BuildOptions {
        root,
        out: &tmp,
        dev_script: Some(&script),
        minify: site.minify,
    };
    let output = build::build(&options).and_then(|output| {
        let _guard = site.swap.write().unwrap();
        if site.out.exists() {
            std::fs::remove_dir_all(&site.out)?;
        }
        std::fs::rename(&tmp, &site.out)?;
        *site.url.write().unwrap() = output.site_url.clone();
        Ok(output)
    });
    match output {
        Ok(output) => {
            for d in &output.diagnostics {
                d.emit(format);
            }
            let time = now();
            match output.diagnostics.len() {
                0 => println!("[{time}] site rebuilt"),
                1 => println!("[{time}] site rebuilt (1 warning)"),
                n => println!("[{time}] site rebuilt ({n} warnings)"),
            }
            site.version.set(next);
        }
        Err(e) => eprintln!("[{}] build failed: {e:?}", now()),
    }
}

/// Serve the site on each of the `addrs`, printing build warnings in `format`,
/// and minifying the CSS if `minify`.
pub fn serve(
    root: &Path,
    out: &Path,
    addrs: &[IpAddr],
    port: u16,
    format: MessageFormat,
    minify: bool,
) -> Result<()> {
    // Bind every address first, so that an error is reported before building.
    let servers = addrs
        .iter()
        .filter_map(|&ip| {
            let addr = SocketAddr::new(ip, port);
            Server::http(addr)
                .inspect_err(|e| println!("Error binding {addr}: {e}"))
                .ok()
        })
        .collect::<Vec<_>>();
    if servers.is_empty() {
        bail!("All serve bindings fail");
    }
    let site = Arc::new(Site {
        out: out.to_path_buf(),
        version: Version::default(),
        swap: RwLock::new(()),
        url: RwLock::default(),
        minify,
    });
    rebuild(root, &site, format);

    let (tx, rx) = std::sync::mpsc::channel();
    let mut watcher = notify::recommended_watcher(tx)?;
    for path in WATCHED {
        let path = root.join(path);
        if path.exists() {
            watcher.watch(&path, RecursiveMode::Recursive)?;
        }
    }
    {
        let (root, site) = (root.to_path_buf(), site.clone());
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
                rebuild(&root, &site, format);
            }
        });
    }

    for server in &servers {
        println!("serving on http://{}", server.server_addr());
    }
    std::thread::scope(|scope| {
        for server in &servers {
            scope.spawn(|| handle_requests(server, &site));
        }
    });
    Ok(())
}

fn handle_requests(server: &Server, site: &Arc<Site>) {
    let local_addr = server.server_addr().to_string();
    for request in server.incoming_requests() {
        let url = request
            .url()
            .split(['?', '#'])
            .next()
            .unwrap_or("/")
            .to_string();
        if url == "/__reload" {
            let site = site.clone();
            std::thread::spawn(move || notify_reloads(request, &site.version));
            continue;
        }
        let origin = request_origin(&request, &local_addr);
        let response = {
            let _guard = site.swap.read().unwrap();
            let out = &site.out;
            let site_url = site.url.read().unwrap();
            let rewrite = |data| with_request_origin(data, &site_url, &origin);
            resolve(out, &url)
                .and_then(|path| file_response(&path, 200, rewrite))
                .or_else(|| file_response(&out.join("404.html"), 404, rewrite))
                .unwrap_or_else(|| not_found(site.version.get()))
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

/// The origin the client reached the server at, e.g. `http://192.168.0.5:4000`,
/// from the `Host` header (`local_addr` without one) and `X-Forwarded-Proto`,
/// set by proxies and tunnels that serve it over HTTPS.
fn request_origin(request: &Request, local_addr: &str) -> String {
    let header = |name: &'static str| {
        request
            .headers()
            .iter()
            .find(|h| h.field.equiv(name))
            .map(|h| h.value.as_str())
    };
    // Only allow characters of a host and port, since it is written as is into
    // the page.
    let is_host = |h: &&str| {
        !h.is_empty()
            && h.chars()
                .all(|c| c.is_ascii_alphanumeric() || "-.:[]".contains(c))
    };
    let host = header("Host").filter(is_host).unwrap_or(local_addr);
    let scheme = match header("X-Forwarded-Proto") {
        Some("https") => "https",
        _ => "http",
    };
    format!("{scheme}://{host}")
}

/// Replace `site_url` with `origin` in the `<head>` of an HTML page, so that its
/// metadata (canonical URL, Open Graph tags, ...) points to the server the page
/// was requested from, and link previews can be tested against it.
fn with_request_origin(html: Vec<u8>, site_url: &str, origin: &str) -> Vec<u8> {
    let html = match String::from_utf8(html) {
        Ok(html) => html,
        Err(e) => return e.into_bytes(),
    };
    let Some(end) = html.find("</head>").filter(|_| !site_url.is_empty()) else {
        return html.into_bytes();
    };
    let mut out = html[..end].replace(site_url, origin);
    out.push_str(&html[end..]);
    out.into_bytes()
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

/// A bare 404 page, used when the site has no 404.html (e.g. its first build
/// failed). It includes the reload script, so it reloads once the site builds.
fn not_found(version: u64) -> tiny_http::ResponseBox {
    let html = format!("<!DOCTYPE html><p>not found</p>{}", reload_script(version));
    Response::from_string(html)
        .with_status_code(404)
        .with_header(Header::from_bytes("Content-Type", "text/html; charset=utf-8").unwrap())
        .boxed()
}

/// Respond with the file at `path`, passing it through `rewrite_html` if it is
/// an HTML page.
fn file_response(
    path: &Path,
    status: u16,
    rewrite_html: impl Fn(Vec<u8>) -> Vec<u8>,
) -> Option<tiny_http::ResponseBox> {
    let mut data = std::fs::read(path).ok()?;
    let content_type = match path.extension().and_then(|e| e.to_str()) {
        Some("html") => {
            data = rewrite_html(data);
            "text/html; charset=utf-8"
        }
        Some("css") => "text/css",
        Some("js") => "text/javascript",
        Some("xml") => "application/xml",
        Some("svg") => "image/svg+xml",
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("ico") => "image/x-icon",
        _ => "application/octet-stream",
    };
    Some(
        Response::from_data(data)
            .with_status_code(status)
            .with_header(Header::from_bytes("Content-Type", content_type).unwrap())
            .boxed(),
    )
}
