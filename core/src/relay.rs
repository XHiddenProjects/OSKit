//! The privacy relay, built into OSKit so it runs on the same computer as the app.
//!
//! The browser in your OSKit system asks this relay for a page, and the relay fetches it, so the
//! website sees the relay's address and not the address of the system that asked. It only listens
//! on this computer (127.0.0.1); a virtual machine reaches it at 10.0.2.2.
//!
//! Where the relay's own traffic leaves from depends on the mode:
//!  * Direct: this computer's own address (hides the OS from the site, but not your address).
//!  * Tor: the Tor network (three hops), leaving from an exit in the country you choose.
//!    Needs the free `tor` program. OSKit starts and stops it.
//!  * Proxies: your own list of proxy servers, each tagged with a country, picked per request.
//! Hops: relays can be chained (each one is another OSKit relay you can reach), for more than one hop.
//!
//! What this cannot do: hide pages from whoever runs the exit (the Tor exit, your proxy, or the
//! last relay). Pages that are not HTTPS can be read at the exit. It is not a VPN: only the
//! browser's page requests go through it.
use anyhow::{anyhow, bail, Context, Result};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{IpAddr, TcpListener, TcpStream, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::process::{Child, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const MAX_BYTES: u64 = 2_000_000;
const UA: &str = "Mozilla/5.0 (X11; Linux x86_64; rv:128.0) Gecko/20100101 Firefox/128.0";

/// Countries that can be picked for the exit (ISO code, name).
pub const COUNTRIES: &[(&str, &str)] = &[
    ("ar", "Argentina"), ("au", "Australia"), ("at", "Austria"), ("be", "Belgium"), ("br", "Brazil"), ("bg", "Bulgaria"),
    ("ca", "Canada"), ("cl", "Chile"), ("cz", "Czechia"), ("dk", "Denmark"), ("ee", "Estonia"), ("fi", "Finland"),
    ("fr", "France"), ("de", "Germany"), ("gr", "Greece"), ("hk", "Hong Kong"), ("hu", "Hungary"), ("is", "Iceland"),
    ("in", "India"), ("ie", "Ireland"), ("il", "Israel"), ("it", "Italy"), ("jp", "Japan"), ("lv", "Latvia"),
    ("lt", "Lithuania"), ("lu", "Luxembourg"), ("md", "Moldova"), ("nl", "Netherlands"), ("nz", "New Zealand"),
    ("no", "Norway"), ("pl", "Poland"), ("pt", "Portugal"), ("ro", "Romania"), ("rs", "Serbia"), ("sg", "Singapore"),
    ("sk", "Slovakia"), ("si", "Slovenia"), ("za", "South Africa"), ("kr", "South Korea"), ("es", "Spain"),
    ("se", "Sweden"), ("ch", "Switzerland"), ("tw", "Taiwan"), ("th", "Thailand"), ("tr", "Turkey"), ("ua", "Ukraine"),
    ("gb", "United Kingdom"), ("us", "United States"),
];

#[derive(Clone, Debug, PartialEq)]
pub enum Mode {
    Direct,
    /// Leave through the Tor network from this country code ("" = any country).
    Tor(String),
    /// Proxy servers, each `country=url` (for example `de=socks5://host:1080`).
    Proxies(Vec<(String, String)>),
}

#[derive(Clone, Debug)]
pub struct Config {
    pub port: u16,
    pub token: String,
    pub mode: Mode,
    /// Other OSKit relays to pass requests through first, as `http://host:port|token`.
    pub hops: Vec<String>,
    /// Other relays to try in place of the first hop if it does not answer. Never this computer's own address.
    pub backups: Vec<String>,
    /// Allow fetching private-network addresses (off unless you are testing).
    pub allow_private: bool,
}

impl Default for Config {
    fn default() -> Self {
        Config { port: 8088, token: random_token(), mode: Mode::Direct, hops: Vec::new(), backups: Vec::new(), allow_private: false }
    }
}

pub fn random_token() -> String {
    let mut b = [0u8; 12];
    let _ = getrandom::fill(&mut b);
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// Finds the `tor` program: on the PATH, or inside a Tor Browser folder (Windows, macOS).
pub fn find_tor() -> Option<PathBuf> {
    crate::toolchain::refresh_path();
    if let Some(p) = crate::toolchain::on_path("tor") {
        return Some(p);
    }
    let mut dirs: Vec<PathBuf> = Vec::new();
    if let Some(h) = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")) {
        let h = PathBuf::from(h);
        dirs.push(h.join("Desktop/Tor Browser/Browser/TorBrowser/Tor"));
        dirs.push(h.join("AppData/Local/Tor Browser/Browser/TorBrowser/Tor"));
        dirs.push(h.join("Applications/Tor Browser.app/Contents/MacOS/Tor"));
    }
    dirs.push(PathBuf::from("/Applications/Tor Browser.app/Contents/MacOS/Tor"));
    if let Some(p) = std::env::var_os("LOCALAPPDATA") {
        dirs.push(PathBuf::from(p).join("Tor Browser/Browser/TorBrowser/Tor"));
    }
    dirs.into_iter().flat_map(|d| [d.join("tor.exe"), d.join("tor")]).find(|p| p.is_file())
}

pub fn tor_installed() -> bool {
    find_tor().is_some()
}

/// Shown in the app while the relay starts.
#[derive(Clone, Debug, Default)]
pub struct Status {
    pub text: String,
    pub ready: bool,
    pub requests: u64,
}

pub struct Relay {
    pub status: Arc<Mutex<Status>>,
    stop: Arc<AtomicBool>,
    port: u16,
    tor: Arc<Mutex<Option<Child>>>,
}

impl Relay {
    pub fn start(cfg: Config, dir: &Path) -> Result<Relay> {
        if cfg.token.len() < 8 {
            bail!("The token must be at least 8 characters.");
        }
        let listener = TcpListener::bind(("127.0.0.1", cfg.port)).with_context(|| format!("Port {} is already in use. Pick another port.", cfg.port))?;
        listener.set_nonblocking(true)?;
        let status = Arc::new(Mutex::new(Status { text: "Starting".into(), ready: false, requests: 0 }));
        let stop = Arc::new(AtomicBool::new(false));
        let tor: Arc<Mutex<Option<Child>>> = Arc::new(Mutex::new(None));
        let socks = Arc::new(Mutex::new(None::<String>));
        // Tor starts in the background; the relay answers "not ready" until it is up.
        if let Mode::Tor(cc) = &cfg.mode {
            let (st, tor2, socks2, cc, dir) = (status.clone(), tor.clone(), socks.clone(), cc.clone(), dir.to_path_buf());
            let stop2 = stop.clone();
            std::thread::spawn(move || match start_tor(&cc, &dir, &st, &stop2) {
                Ok((child, port)) => {
                    *tor2.lock().unwrap() = Some(child);
                    *socks2.lock().unwrap() = Some(format!("socks5://127.0.0.1:{port}"));
                    let mut s = st.lock().unwrap();
                    s.ready = true;
                    s.text = if cc.is_empty() { "Running through Tor (any country)".into() } else { format!("Running through Tor, exit in {}", country_name(&cc)) };
                }
                Err(e) => {
                    let mut s = st.lock().unwrap();
                    s.text = format!("Tor did not start: {e}");
                }
            });
        } else {
            let mut s = status.lock().unwrap();
            s.ready = true;
            s.text = match &cfg.mode {
                Mode::Direct => "Running (direct from this computer)".into(),
                _ => "Running through your proxies".into(),
            };
        }
        let (st, stop2, port) = (status.clone(), stop.clone(), cfg.port);
        let cfg = Arc::new(cfg);
        std::thread::spawn(move || {
            while !stop2.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((conn, _)) => {
                        let (cfg, st, socks) = (cfg.clone(), st.clone(), socks.clone());
                        std::thread::spawn(move || {
                            let _ = conn.set_nonblocking(false);
                            let _ = handle(conn, &cfg, &st, &socks);
                        });
                    }
                    Err(_) => std::thread::sleep(Duration::from_millis(40)),
                }
            }
        });
        Ok(Relay { status, stop, port, tor })
    }

    pub fn address(&self) -> String {
        format!("127.0.0.1:{}", self.port)
    }

    /// The address a virtual machine uses to reach the relay on this computer.
    pub fn address_for_vm(&self) -> String {
        format!("10.0.2.2:{}", self.port)
    }

    pub fn stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(mut c) = self.tor.lock().unwrap().take() {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}

impl Drop for Relay {
    fn drop(&mut self) {
        self.stop();
    }
}

pub fn country_name(cc: &str) -> String {
    COUNTRIES.iter().find(|(c, _)| *c == cc).map_or(cc.to_string(), |(_, n)| n.to_string())
}

fn start_tor(cc: &str, dir: &Path, st: &Arc<Mutex<Status>>, stop: &Arc<AtomicBool>) -> Result<(Child, u16)> {
    let tor = find_tor().ok_or_else(|| anyhow!("The free Tor program is not installed. Install \"tor\" with your package manager, then start the relay again."))?;
    if !cc.is_empty() && !COUNTRIES.iter().any(|(c, _)| *c == cc) {
        bail!("Unknown country code.");
    }
    let data = dir.join("tor-data");
    std::fs::create_dir_all(&data)?;
    // A free local port for Tor's own proxy.
    let port = TcpListener::bind(("127.0.0.1", 0))?.local_addr()?.port();
    let mut rc = format!("SocksPort 127.0.0.1:{port}\nDataDirectory {}\nAvoidDiskWrites 1\nClientOnly 1\nLog notice stdout\n", data.display());
    if !cc.is_empty() {
        rc += &format!("ExitNodes {{{cc}}}\nStrictNodes 1\n");
    }
    let rcfile: PathBuf = dir.join("torrc");
    std::fs::write(&rcfile, rc)?;
    let mut child = crate::quiet::command(tor.to_str().unwrap_or("tor")).arg("-f").arg(&rcfile).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().context("Could not start Tor")?;
    let out = child.stdout.take().ok_or_else(|| anyhow!("no output"))?;
    let (tx, rx) = std::sync::mpsc::channel::<String>();
    std::thread::spawn(move || {
        for l in BufReader::new(out).lines().map_while(Result::ok) {
            if tx.send(l).is_err() {
                break;
            }
        }
    });
    let t0 = Instant::now();
    loop {
        if stop.load(Ordering::Relaxed) {
            let _ = child.kill();
            bail!("stopped");
        }
        if t0.elapsed() > Duration::from_secs(180) {
            let _ = child.kill();
            bail!("it took longer than 3 minutes to connect (is the internet reachable?)");
        }
        match rx.recv_timeout(Duration::from_millis(500)) {
            Ok(l) => {
                if let Some(i) = l.find("Bootstrapped ") {
                    st.lock().unwrap().text = format!("Connecting to Tor: {}", &l[i + 13..].split(':').next().unwrap_or(""));
                    if l.contains("Bootstrapped 100%") {
                        return Ok((child, port));
                    }
                }
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
            Err(_) => bail!("Tor closed unexpectedly (a bad country choice or setting?)"),
        }
    }
}

fn pct_decode(s: &str) -> String {
    let b = s.as_bytes();
    let (mut o, mut i) = (Vec::new(), 0);
    while i < b.len() {
        match b[i] {
            b'%' if i + 2 < b.len() => {
                if let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                    o.push(v);
                    i += 3;
                    continue;
                }
                o.push(b'%');
                i += 1;
            }
            b'+' => {
                o.push(b' ');
                i += 1;
            }
            c => {
                o.push(c);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&o).into_owned()
}

pub fn pct_encode(s: &str) -> String {
    let mut o = String::new();
    for c in s.bytes() {
        if c.is_ascii_alphanumeric() || b"-_.~".contains(&c) {
            o.push(c as char);
        } else {
            o += &format!("%{c:02X}");
        }
    }
    o
}

fn reply(c: &mut TcpStream, code: u16, text: &str, ctype: &str, extra: &str, body: &[u8]) {
    let h = format!("HTTP/1.1 {code} {text}\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n{extra}\r\n", body.len());
    let _ = c.write_all(h.as_bytes());
    let _ = c.write_all(body);
}

fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0, |x, (p, q)| x | (p ^ q)) == 0
}

fn handle(mut c: TcpStream, cfg: &Config, st: &Arc<Mutex<Status>>, socks: &Arc<Mutex<Option<String>>>) -> Result<()> {
    c.set_read_timeout(Some(Duration::from_secs(10)))?;
    let mut line = String::new();
    BufReader::new(&c).read_line(&mut line)?;
    let target = line.split_whitespace().nth(1).unwrap_or("").to_string();
    let (path, query) = target.split_once('?').unwrap_or((&target, ""));
    let q = |k: &str| query.split('&').find_map(|p| p.split_once('=').filter(|(a, _)| *a == k).map(|(_, v)| pct_decode(v))).unwrap_or_default();
    if path == "/status" {
        let s = st.lock().unwrap().clone();
        reply(&mut c, 200, "OK", "text/plain", "", format!("ready={} text={}", s.ready, s.text).as_bytes());
        return Ok(());
    }
    if path != "/fetch" {
        reply(&mut c, 404, "Not Found", "text/plain", "", b"OSKit relay");
        return Ok(());
    }
    if !same(&q("t"), &cfg.token) {
        reply(&mut c, 403, "Forbidden", "text/plain", "", b"wrong token");
        return Ok(());
    }
    if !st.lock().unwrap().ready {
        reply(&mut c, 503, "Service Unavailable", "text/plain", "", b"The relay is still connecting. Try again in a moment.");
        return Ok(());
    }
    st.lock().unwrap().requests += 1;
    let url = q("url");
    let cc = q("cc");
    let mut via: Vec<String> = q("via").split(',').filter(|s| !s.is_empty()).map(str::to_string).collect();
    // Hops: the first of ours (or of the request) is the next stop.
    let mut next: Vec<String> = cfg.hops.clone();
    next.append(&mut via);
    let result = if let Some(first) = next.first().cloned() {
        // If the first relay does not answer, try the backups in turn. Never fall back to a direct
        // connection: that would show your real address.
        let mut r = via_hop(&first, &next[1..], &url, &cc);
        for b in &cfg.backups {
            if r.is_ok() {
                break;
            }
            r = via_hop(b, &next[1..], &url, &cc);
        }
        r
    } else {
        exit_fetch(cfg, socks, &url, &cc)
    };
    match result {
        Ok((code, ctype, fin, body)) => reply(&mut c, code, "OK", &ctype, &format!("X-Final-URL: {fin}\r\n"), &body),
        Err(e) => reply(&mut c, 502, "Bad Gateway", "text/plain", "", e.to_string().as_bytes()),
    }
    Ok(())
}

fn via_hop(hop: &str, rest: &[String], url: &str, cc: &str) -> Result<(u16, String, String, Vec<u8>)> {
    let (base, token) = hop.split_once('|').unwrap_or((hop, ""));
    let base = base.trim_end_matches('/');
    let mut u = format!("{base}/fetch?url={}&t={}&cc={}", pct_encode(url), pct_encode(token), pct_encode(cc));
    if !rest.is_empty() {
        u += &format!("&via={}", pct_encode(&rest.join(",")));
    }
    let agent: ureq::Agent = ureq::Agent::config_builder().http_status_as_error(false).max_redirects(0).timeout_global(Some(Duration::from_secs(60))).build().into();
    let mut r = agent.get(&u).call().map_err(|e| anyhow!("The next relay could not be reached: {e}"))?;
    let code = r.status().as_u16();
    let fin = r.headers().get("x-final-url").and_then(|v| v.to_str().ok()).unwrap_or(url).to_string();
    let ctype = r.headers().get("content-type").and_then(|v| v.to_str().ok()).unwrap_or("text/plain").to_string();
    let body = r.body_mut().with_config().limit(MAX_BYTES + 1000).read_to_vec()?;
    Ok((code, ctype, fin, body))
}

fn blocked_host(host: &str, remote_dns: bool, allow_private: bool) -> bool {
    if allow_private {
        return false;
    }
    let h = host.trim_matches(|c| c == '[' || c == ']').to_ascii_lowercase();
    if h == "localhost" || h.ends_with(".local") || h.ends_with(".internal") || h.ends_with(".lan") || h.ends_with(".home") || (!h.contains('.') && !h.contains(':')) {
        return true;
    }
    let bad = |ip: IpAddr| match ip {
        IpAddr::V4(v) => v.is_private() || v.is_loopback() || v.is_link_local() || v.is_unspecified() || v.is_broadcast() || v.octets()[0] >= 224 || (v.octets()[0] == 100 && (64..128).contains(&v.octets()[1])),
        IpAddr::V6(v) => v.is_loopback() || v.is_unspecified() || (v.segments()[0] & 0xfe00) == 0xfc00 || (v.segments()[0] & 0xffc0) == 0xfe80 || v.is_multicast(),
    };
    if let Ok(ip) = h.parse::<IpAddr>() {
        return bad(ip);
    }
    // With a proxy, the proxy looks the name up (so our own lookup would leak it).
    if remote_dns {
        return false;
    }
    match (h.as_str(), 80).to_socket_addrs() {
        Ok(a) => a.into_iter().any(|s| bad(s.ip())),
        Err(_) => true,
    }
}

fn host_of(url: &str) -> Option<String> {
    let rest = url.split_once("://")?.1;
    let auth = rest.split(['/', '?', '#']).next()?;
    let auth = auth.rsplit('@').next()?;
    let h = if auth.starts_with('[') { auth.split(']').next()?.to_string() + "]" } else { auth.split(':').next()?.to_string() };
    Some(h)
}

fn exit_fetch(cfg: &Config, socks: &Arc<Mutex<Option<String>>>, url: &str, cc: &str) -> Result<(u16, String, String, Vec<u8>)> {
    let proxy_url: Option<String> = match &cfg.mode {
        Mode::Direct => None,
        Mode::Tor(_) => Some(socks.lock().unwrap().clone().ok_or_else(|| anyhow!("Tor is not connected"))?),
        Mode::Proxies(list) => {
            // Every proxy for the country is a backup for the others.
            let picks: Vec<String> = list.iter().filter(|(c, _)| cc.is_empty() || c.eq_ignore_ascii_case(cc)).map(|(_, u)| u.clone()).collect();
            if picks.is_empty() {
                bail!("No proxy is set for that country.");
            }
            let mut last = anyhow!("no proxy answered");
            for p in picks {
                match fetch_via(cfg, Some(p), url) {
                    Ok(r) => return Ok(r),
                    Err(e) => last = e,
                }
            }
            return Err(anyhow!("Every proxy for that country failed: {last}"));
        }
    };
    fetch_via(cfg, proxy_url, url)
}

fn fetch_via(cfg: &Config, proxy_url: Option<String>, url: &str) -> Result<(u16, String, String, Vec<u8>)> {
    let mut cur = url.to_string();
    for _ in 0..6 {
        if !(cur.starts_with("http://") || cur.starts_with("https://")) {
            bail!("Only http and https addresses work.");
        }
        let host = host_of(&cur).ok_or_else(|| anyhow!("Bad address."))?;
        if blocked_host(&host, proxy_url.is_some(), cfg.allow_private) {
            bail!("The relay will not fetch addresses on your own network.");
        }
        let mut b = ureq::Agent::config_builder().http_status_as_error(false).max_redirects(0).user_agent(UA).timeout_global(Some(Duration::from_secs(30)));
        if let Some(p) = &proxy_url {
            b = b.proxy(Some(ureq::Proxy::new(p).map_err(|e| anyhow!("Bad proxy address: {e}"))?));
        }
        let agent: ureq::Agent = b.build().into();
        let mut r = agent
            .get(&cur)
            .header("Accept", "text/html,text/plain,*/*;q=0.5")
            .header("Accept-Language", "en-US,en;q=0.5")
            .header("DNT", "1")
            .call()
            .map_err(|e| anyhow!("Could not reach the site: {e}"))?;
        let code = r.status().as_u16();
        if (300..400).contains(&code) {
            if let Some(l) = r.headers().get("location").and_then(|v| v.to_str().ok()) {
                cur = join(&cur, l);
                continue;
            }
        }
        let ctype = r.headers().get("content-type").and_then(|v| v.to_str().ok()).unwrap_or("text/html").to_string();
        let mut body = Vec::new();
        r.body_mut().as_reader().take(MAX_BYTES).read_to_end(&mut body)?;
        return Ok((code, ctype, cur, body));
    }
    bail!("Too many redirects.")
}

fn join(base: &str, l: &str) -> String {
    if l.starts_with("http://") || l.starts_with("https://") {
        return l.to_string();
    }
    let (scheme, rest) = base.split_once("://").unwrap_or(("http", base));
    let host = rest.split('/').next().unwrap_or("");
    if let Some(r) = l.strip_prefix("//") {
        return format!("{scheme}://{r}");
    }
    if l.starts_with('/') {
        return format!("{scheme}://{host}{l}");
    }
    let dir = rest.rsplit_once('/').map_or(host, |(d, _)| d);
    format!("{scheme}://{dir}/{l}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fetches_through_the_relay_and_checks_the_token() {
        // A tiny web page on this computer.
        let web = TcpListener::bind("127.0.0.1:0").unwrap();
        let wp = web.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for s in web.incoming().flatten() {
                let mut s = s;
                let mut b = [0u8; 512];
                let _ = s.read(&mut b);
                let _ = s.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: 12\r\nConnection: close\r\n\r\n<p>hello</p>\n");
            }
        });
        let dir = std::env::temp_dir().join("oskit-relay-test");
        let port = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let cfg = Config { port, token: "secret-token".into(), mode: Mode::Direct, hops: vec![], backups: vec![], allow_private: true };
        let r = Relay::start(cfg, &dir).unwrap();
        let get = |path: String| {
            let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
            s.write_all(format!("GET {path} HTTP/1.1\r\nHost: x\r\n\r\n").as_bytes()).unwrap();
            let mut o = String::new();
            s.read_to_string(&mut o).unwrap();
            o
        };
        let ok = get(format!("/fetch?url={}&t=secret-token", pct_encode(&format!("http://127.0.0.1:{wp}/"))));
        assert!(ok.starts_with("HTTP/1.1 200"), "{ok}");
        assert!(ok.contains("<p>hello</p>") && ok.to_lowercase().contains("x-final-url"), "{ok}");
        assert!(get(format!("/fetch?url={}&t=nope", pct_encode("http://127.0.0.1/"))).starts_with("HTTP/1.1 403"));
        // A second relay in front of the first: two hops.
        let port2 = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let cfg2 = Config { port: port2, token: "other-token".into(), mode: Mode::Direct, hops: vec![format!("http://127.0.0.1:{port}|secret-token")], backups: vec![], allow_private: true };
        let r2 = Relay::start(cfg2, &dir).unwrap();
        let mut s = TcpStream::connect(("127.0.0.1", port2)).unwrap();
        s.write_all(format!("GET /fetch?url={}&t=other-token HTTP/1.1\r\n\r\n", pct_encode(&format!("http://127.0.0.1:{wp}/"))).as_bytes()).unwrap();
        let mut o = String::new();
        s.read_to_string(&mut o).unwrap();
        assert!(o.starts_with("HTTP/1.1 200") && o.contains("hello"), "{o}");
        // A dead first hop: the backup relay answers instead.
        let dead = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let port3 = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let cfg3 = Config { port: port3, token: "third-token".into(), mode: Mode::Direct, hops: vec![format!("http://127.0.0.1:{dead}|x")], backups: vec![format!("http://127.0.0.1:{port}|secret-token")], allow_private: true };
        let r3 = Relay::start(cfg3, &dir).unwrap();
        let mut s = TcpStream::connect(("127.0.0.1", port3)).unwrap();
        s.write_all(format!("GET /fetch?url={}&t=third-token HTTP/1.1\r\n\r\n", pct_encode(&format!("http://127.0.0.1:{wp}/"))).as_bytes()).unwrap();
        let mut o = String::new();
        s.read_to_string(&mut o).unwrap();
        assert!(o.starts_with("HTTP/1.1 200") && o.contains("hello"), "{o}");
        r3.stop();
        assert!(r.status.lock().unwrap().requests >= 2);
        r.stop();
        r2.stop();
    }

    #[test]
    fn private_addresses_are_refused() {
        assert!(blocked_host("192.168.1.1", false, false));
        assert!(blocked_host("localhost", false, false));
        assert!(blocked_host("10.0.0.5", true, false));
        assert!(!blocked_host("93.184.216.34", false, false));
        assert!(!blocked_host("example.com", true, false));
    }
}
