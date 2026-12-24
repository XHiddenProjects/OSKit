//! Network and server tools: a small web server for the Shared folder (runs as a background
//! service between key presses), and a Wi-Fi scan when the firmware has a Wi-Fi driver.
use alloc::{boxed::Box, format, string::{String, ToString}, vec, vec::Vec};
use core::{ffi::c_void, ptr, time::Duration};
use uefi::boot::{self, EventType, ScopedProtocol, Tpl};
use uefi::prelude::*;
use uefi::proto::unsafe_protocol;
use uefi_raw::protocol::driver::ServiceBindingProtocol;
use uefi_raw::protocol::network::tcp4::*;
use uefi_raw::Ipv4Address;

#[derive(Debug)]
#[unsafe_protocol(Tcp4Protocol::SERVICE_BINDING_GUID)]
#[repr(transparent)]
struct Tcp4Binding(ServiceBindingProtocol);

#[derive(Debug)]
#[unsafe_protocol(Tcp4Protocol::GUID)]
#[repr(transparent)]
struct Tcp4(Tcp4Protocol);

static mut DEFERRED: Vec<uefi::Event> = Vec::new();

#[allow(static_mut_refs)]
fn defer(ev: uefi::Event) {
    // SAFETY: single-threaded.
    unsafe { DEFERRED.push(ev) };
}

/// Events are closed only after the connection is gone, so the network driver never signals a dead event.
#[allow(static_mut_refs)]
fn flush() {
    // SAFETY: single-threaded.
    for e in unsafe { core::mem::take(&mut DEFERRED) } {
        let _ = boot::close_event(e);
    }
}

/// Debug hook (silent: the text console would draw over the screen).
fn t(_m: &str) {}

unsafe extern "efiapi" fn noop(_e: uefi::Event, _c: Option<ptr::NonNull<c_void>>) {}

struct Server {
    binding: ScopedProtocol<Tcp4Binding>,
    listener: Handle,
    ev: uefi::Event,
    tcp: Option<ScopedProtocol<Tcp4>>,
    token: Box<Tcp4ListenToken>,
    port: u16,
    pub served: u32,
}

static mut SERVER: Option<Server> = None;

#[allow(static_mut_refs)]
fn server() -> Option<&'static mut Server> {
    // SAFETY: the firmware environment is single-threaded; the server is only touched from the main loop.
    unsafe { SERVER.as_mut() }
}

pub fn running() -> bool {
    server().is_some()
}

pub fn port() -> u16 {
    server().map_or(0, |s| s.port)
}

pub fn served() -> u32 {
    server().map_or(0, |s| s.served)
}

fn new_event() -> uefi::Result<uefi::Event> {
    // SAFETY: the callback does nothing; the event is closed when the server stops.
    unsafe { boot::create_event(EventType::NOTIFY_SIGNAL, Tpl::CALLBACK, Some(noop), None) }
}

pub fn start(port: u16) -> Result<(), String> {
    if running() {
        return Ok(());
    }
    let hs = boot::find_handles::<Tcp4Binding>().map_err(|_| "This computer has no network stack (no TCP). The firmware must support networking.".to_string())?;
    let nic = *hs.first().ok_or("No network adapter found.")?;
    // SAFETY: stays installed while the network stack is up.
    let mut binding = unsafe { boot::open_protocol::<Tcp4Binding>(boot::OpenProtocolParams { handle: nic, agent: boot::image_handle(), controller: None }, boot::OpenProtocolAttributes::GetProtocol) }.map_err(|e| format!("Network service unavailable ({:?}).", e.status()))?;
    let mut child: *mut c_void = ptr::null_mut();
    // SAFETY: valid binding; `child` outlives the call.
    let st = unsafe { (binding.0.create_child)(&mut binding.0, &mut child) };
    if st != Status::SUCCESS {
        return Err(format!("Could not create a network connection ({st:?})."));
    }
    // SAFETY: the firmware just wrote a valid handle.
    let listener = unsafe { Handle::from_ptr(child) }.ok_or("No handle.")?;
    let fail = |binding: &mut ScopedProtocol<Tcp4Binding>, m: String| -> Result<(), String> {
        // SAFETY: destroying the child we made.
        let _ = unsafe { (binding.0.destroy_child)(&mut binding.0, listener.as_ptr()) };
        Err(m)
    };
    // SAFETY: closed (dropped) before the child is destroyed.
    let tcp = match unsafe { boot::open_protocol::<Tcp4>(boot::OpenProtocolParams { handle: listener, agent: boot::image_handle(), controller: None }, boot::OpenProtocolAttributes::GetProtocol) } {
        Ok(t) => t,
        Err(e) => return fail(&mut binding, format!("TCP unavailable ({:?}).", e.status())),
    };
    let mut tcp = tcp;
    let cfg = Tcp4ConfigData {
        type_of_service: 0,
        time_to_live: 64,
        access_point: Tcp4AccessPoint { use_default_address: true.into(), station_address: Ipv4Address([0; 4]), subnet_mask: Ipv4Address([0; 4]), station_port: port, remote_address: Ipv4Address([0; 4]), remote_port: 0, active_flag: false.into() },
        control_option: ptr::null_mut(),
    };
    // SAFETY: valid protocol and config.
    let st = unsafe { (tcp.0.configure)(&mut tcp.0, &cfg) };
    if st != Status::SUCCESS {
        drop(tcp);
        return fail(&mut binding, format!("The server could not listen on port {port} ({st:?}). Is the network set up (an IP address)?"));
    }
    let ev = match new_event() {
        Ok(e) => e,
        Err(_) => {
            drop(tcp);
            return fail(&mut binding, "No event.".into());
        }
    };
    let evp = ev.as_ptr();
    let mut s = Server { binding, listener, ev, tcp: Some(tcp), token: Box::new(Tcp4ListenToken { completion_token: Tcp4CompletionToken { event: evp, status: Status::NOT_READY }, new_child_handle: ptr::null_mut() }), port, served: 0 };
    if !arm(&mut s) {
        stop_server(s);
        return Err("The server could not start listening.".into());
    }
    // SAFETY: single-threaded.
    unsafe { SERVER = Some(s) };
    Ok(())
}

fn arm(s: &mut Server) -> bool {
    s.token.completion_token.status = Status::NOT_READY;
    s.token.new_child_handle = ptr::null_mut();
    let t: *mut Tcp4ListenToken = &mut *s.token;
    let tcp = s.tcp.as_mut().unwrap();
    // SAFETY: the token lives in a Box as long as the server.
    unsafe { (tcp.0.accept)(&mut tcp.0, t) == Status::SUCCESS }
}

fn stop_server(mut s: Server) {
    if let Some(mut t) = s.tcp.take() {
        // SAFETY: cancels our pending accept.
        let _ = unsafe { (t.0.cancel)(&mut t.0, ptr::null_mut()) };
        drop(t);
    }
    let _ = boot::close_event(s.ev);
    // SAFETY: destroying the child we made.
    let _ = unsafe { (s.binding.0.destroy_child)(&mut s.binding.0, s.listener.as_ptr()) };
}

#[allow(static_mut_refs)]
pub fn stop() {
    // SAFETY: single-threaded.
    if let Some(s) = unsafe { SERVER.take() } {
        stop_server(s);
    }
}

/// Runs a little of the server: accepts and answers at most one visitor.
pub fn poll(folder: &str, read: &dyn Fn(&str) -> Option<Vec<u8>>, list: &dyn Fn(&str) -> Vec<(String, bool)>) -> Option<String> {
    let s = server()?;
    {
        let tcp = s.tcp.as_mut().unwrap();
        // SAFETY: valid protocol.
        let _ = unsafe { (tcp.0.poll)(&mut tcp.0) };
    }
    let st = s.token.completion_token.status;
    if st == Status::NOT_READY {
        return None;
    }
    let mut ev = format!("accept {st:?}");
    if st == Status::SUCCESS && !s.token.new_child_handle.is_null() {
        // SAFETY: the firmware gave us a valid handle.
        if let Some(h) = unsafe { Handle::from_ptr(s.token.new_child_handle) } {
            ev += &format!(" {}", answer(s, h, folder, read, list));
            s.served += 1;
        }
    }
    if !arm(s) {
        stop();
        ev += " rearm-failed";
    }
    Some(ev)
}

fn wait<F: Fn() -> bool>(tcp: &mut ScopedProtocol<Tcp4>, done: F, ms: u64) -> bool {
    let mut t = 0;
    while !done() {
        // SAFETY: valid protocol.
        let _ = unsafe { (tcp.0.poll)(&mut tcp.0) };
        boot::stall(Duration::from_micros(500));
        t += 1;
        if t > ms * 2 {
            return false;
        }
    }
    true
}

fn answer(s: &mut Server, child: Handle, folder: &str, read: &dyn Fn(&str) -> Option<Vec<u8>>, list: &dyn Fn(&str) -> Vec<(String, bool)>) -> String {
    // SAFETY: closed before the child is destroyed.
    let Ok(mut tcp) = (unsafe { boot::open_protocol::<Tcp4>(boot::OpenProtocolParams { handle: child, agent: boot::image_handle(), controller: None }, boot::OpenProtocolAttributes::GetProtocol) }) else {
        // SAFETY: destroying the child accept gave us.
        let _ = unsafe { (s.binding.0.destroy_child)(&mut s.binding.0, child.as_ptr()) };
        return "open-failed".into();
    };
    t("answer");
    let mut buf = vec![0u8; 4096];
    let frag = Tcp4FragmentData { fragment_length: 4096, fragment_buffer: buf.as_mut_ptr().cast() };
    let rx = Box::into_raw(Box::new(Tcp4ReceiveData { urgent_flag: false.into(), data_length: 4096, fragment_count: 1, fragment_table: [] }));
    // The fragment table is a flexible array: allocate header + one fragment together.
    // SAFETY: layout matches the UEFI definition (header followed by the fragment table).
    let rx = unsafe {
        drop(Box::from_raw(rx));
        let mut mem = vec![0u8; core::mem::size_of::<Tcp4ReceiveData>() + core::mem::size_of::<Tcp4FragmentData>()];
        let p = mem.as_mut_ptr() as *mut Tcp4ReceiveData;
        (*p).urgent_flag = false.into();
        (*p).data_length = 4096;
        (*p).fragment_count = 1;
        let ft = (p as *mut u8).add(core::mem::size_of::<Tcp4ReceiveData>()) as *mut Tcp4FragmentData;
        ptr::write(ft, Tcp4FragmentData { fragment_length: frag.fragment_length, fragment_buffer: frag.fragment_buffer });
        core::mem::forget(mem);
        p
    };
    let ev = new_event().ok();
    let mut request = String::new();
    if let Some(ev) = ev {
        let mut tok = Box::new(Tcp4IoToken { completion_token: Tcp4CompletionToken { event: ev.as_ptr(), status: Status::NOT_READY }, packet: Tcp4Packet { rx_data: rx } });
        let tp: *mut Tcp4IoToken = &mut *tok;
        // SAFETY: token and buffers outlive the wait (or the cancel below).
        let st = unsafe { (tcp.0.receive)(&mut tcp.0, tp) };
        if st == Status::SUCCESS {
            let tp2 = tp;
            let got = wait(&mut tcp, || unsafe { ptr::read_volatile(&(*tp2).completion_token.status) } != Status::NOT_READY, 2000);
            if !got {
                // SAFETY: abort the receive so the buffers are free again.
                let _ = unsafe { (tcp.0.cancel)(&mut tcp.0, &mut tok.completion_token) };
            } else if tok.completion_token.status == Status::SUCCESS {
                // SAFETY: the driver wrote data_length bytes into our buffer.
                let n = unsafe { (*rx).data_length } as usize;
                request = String::from_utf8_lossy(&buf[..n.min(4096)]).into_owned();
            }
        }
        defer(ev);
    }
    let note = format!("req={}", request.lines().next().unwrap_or("(none)"));
    t("received");
    let first = request.lines().next().unwrap_or("");
    let mut parts = first.split_whitespace();
    let (method, path) = (parts.next().unwrap_or(""), parts.next().unwrap_or("/"));
    let (code, ctype, body) = respond(method, path, folder, read, list);
    let head = format!("HTTP/1.1 {code}\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nConnection: close\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\nContent-Security-Policy: default-src 'none'; style-src 'unsafe-inline'; img-src data:\r\n\r\n", body.len());
    let mut data = head.into_bytes();
    if method != "HEAD" {
        data.extend_from_slice(&body);
    }
    if !request.is_empty() {
        send(&mut tcp, &mut data);
    }
    t("sent");
    // Close politely; if the visitor does not finish in time, reset the connection.
    close(&mut tcp, false, 3000);
    if !closed(&mut tcp) {
        t("reset");
        close(&mut tcp, true, 1500);
    }
    t("closed");
    drop(tcp);
    t("dropped");
    // SAFETY: destroying the child accept gave us.
    let _ = unsafe { (s.binding.0.destroy_child)(&mut s.binding.0, child.as_ptr()) };
    t("destroyed");
    flush();
    note
}

fn state(tcp: &mut ScopedProtocol<Tcp4>) -> i32 {
    let mut st = Tcp4ConnectionState::CLOSED;
    // SAFETY: valid protocol; only the state is requested.
    let r = unsafe { (tcp.0.get_mode_data)(&tcp.0, &mut st, ptr::null_mut(), ptr::null_mut(), ptr::null_mut(), ptr::null_mut()) };
    if r == Status::SUCCESS { st.0 } else { 0 }
}

fn closed(tcp: &mut ScopedProtocol<Tcp4>) -> bool {
    state(tcp) == 0
}

/// Asks the connection to close and waits a limited time. Never cancels the request, so the driver
/// never meets a half-finished token; the event is closed only after the connection is destroyed.
fn close(tcp: &mut ScopedProtocol<Tcp4>, abort: bool, ms: u64) {
    let Ok(ev) = new_event() else { return };
    let mut ct = Box::new(Tcp4CloseToken { completion_token: Tcp4CompletionToken { event: ev.as_ptr(), status: Status::NOT_READY }, abort_on_close: abort.into() });
    let cp: *mut Tcp4CloseToken = &mut *ct;
    // SAFETY: the token is leaked on purpose (see above), so it outlives any later completion.
    unsafe {
        if (tcp.0.close)(&mut tcp.0, cp) == Status::SUCCESS {
            core::mem::forget(ct);
            let ok = wait(tcp, || ptr::read_volatile(&(*cp).completion_token.status) != Status::NOT_READY, ms);
            t(if ok { "close completed" } else { "close timed out" });
        }
    }
    defer(ev);
}

fn send(tcp: &mut ScopedProtocol<Tcp4>, data: &mut Vec<u8>) {
    let Ok(ev) = new_event() else { return };
    let mem_len = core::mem::size_of::<Tcp4TransmitData>() + core::mem::size_of::<Tcp4FragmentData>();
    let mut mem = vec![0u8; mem_len];
    let p = mem.as_mut_ptr() as *mut Tcp4TransmitData;
    // SAFETY: header followed by one fragment, as the UEFI definition requires.
    unsafe {
        (*p).push = true.into();
        (*p).urgent = false.into();
        (*p).data_length = data.len() as u32;
        (*p).fragment_count = 1;
        let ft = (p as *mut u8).add(core::mem::size_of::<Tcp4TransmitData>()) as *mut Tcp4FragmentData;
        ptr::write(ft, Tcp4FragmentData { fragment_length: data.len() as u32, fragment_buffer: data.as_mut_ptr().cast() });
    }
    let mut tok = Box::new(Tcp4IoToken { completion_token: Tcp4CompletionToken { event: ev.as_ptr(), status: Status::NOT_READY }, packet: Tcp4Packet { tx_data: p } });
    let tp: *mut Tcp4IoToken = &mut *tok;
    // SAFETY: buffers and token outlive the wait or the cancel.
    if unsafe { (tcp.0.transmit)(&mut tcp.0, tp) } == Status::SUCCESS {
        let ok = wait(tcp, || unsafe { ptr::read_volatile(&(*tp).completion_token.status) } != Status::NOT_READY, 4000);
        t(if ok { "tx completed" } else { "tx timed out" });
        if !ok {
            // SAFETY: abort.
            let _ = unsafe { (tcp.0.cancel)(&mut tcp.0, &mut tok.completion_token) };
        }
    }
    defer(ev);
}

fn esc(s: &str) -> String {
    s.chars().map(|c| match c { '<' => "&lt;".into(), '>' => "&gt;".into(), '&' => "&amp;".into(), '"' => "&quot;".into(), c => c.to_string() }).collect()
}

fn mime(name: &str) -> &'static str {
    let e = name.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    match e.as_str() {
        "html" | "htm" => "text/html; charset=utf-8",
        "txt" | "md" | "log" | "csv" => "text/plain; charset=utf-8",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "pdf" => "application/pdf",
        _ => "application/octet-stream",
    }
}

fn respond(method: &str, path: &str, folder: &str, read: &dyn Fn(&str) -> Option<Vec<u8>>, list: &dyn Fn(&str) -> Vec<(String, bool)>) -> (&'static str, &'static str, Vec<u8>) {
    if method != "GET" && method != "HEAD" {
        return ("405 Method Not Allowed", "text/plain", b"Only GET".to_vec());
    }
    let path = path.split(['?', '#']).next().unwrap_or("/");
    let mut rel: Vec<&str> = Vec::new();
    for seg in path.split('/').filter(|s| !s.is_empty()) {
        if seg == ".." || seg == "." || seg.contains('\\') || seg.contains('%') || seg.contains(':') {
            return ("400 Bad Request", "text/plain", b"Bad path".to_vec());
        }
        rel.push(seg);
    }
    let full = if rel.is_empty() { folder.to_string() } else { format!("{folder}\\{}", rel.join("\\")) };
    if let Some(d) = read(&full) {
        if d.len() > 1_500_000 {
            return ("413 Payload Too Large", "text/plain", b"File too big for this server".to_vec());
        }
        let name = rel.last().copied().unwrap_or("");
        return ("200 OK", mime(name), d);
    }
    let l = list(&full);
    if rel.is_empty() || !l.is_empty() {
        if let Some(idx) = read(&format!("{full}\\index.html")) {
            return ("200 OK", "text/html; charset=utf-8", idx);
        }
        let mut h = String::from("<!doctype html><meta charset=utf-8><title>Shared</title><body style='font-family:sans-serif'><h1>Shared files</h1><ul>");
        let base = if rel.is_empty() { String::new() } else { format!("/{}", rel.join("/")) };
        for (n, dir) in l {
            let e = esc(&n);
            h += &format!("<li><a href=\"{base}/{e}\">{e}{}</a></li>", if dir { "/" } else { "" });
        }
        h += "</ul>";
        return ("200 OK", "text/html; charset=utf-8", h.into_bytes());
    }
    ("404 Not Found", "text/plain", b"Not found".to_vec())
}

// ---------------------------------------------------------------- Wi-Fi

const WIFI_GUID: uefi::Guid = uefi::guid!("1b0fb9bf-699d-4fdd-a7c3-2546681bf63b");

/// EFI_WIRELESS_MAC_CONNECTION_II_PROTOCOL: only present on firmware with a Wi-Fi driver.
#[repr(C)]
struct WifiProtocol {
    get_networks: unsafe extern "efiapi" fn(this: *mut WifiProtocol, token: *mut GetNetworksToken) -> Status,
    connect: *const c_void,
    disconnect: *const c_void,
}

#[derive(Debug)]
#[unsafe_protocol(WIFI_GUID)]
#[repr(transparent)]
struct Wifi(WifiProtocol);

impl core::fmt::Debug for WifiProtocol {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("WifiProtocol")
    }
}

const MAX_NETWORKS: usize = 32;

/// EFI_80211_NETWORK_DESCRIPTION: network (BSS type, SSID, two pointers) and signal quality.
#[repr(C)]
#[derive(Clone, Copy)]
struct NetDesc {
    bss_type: u32,
    ssid_len: u8,
    ssid: [u8; 32],
    akm: *const c_void,
    cipher: *const c_void,
    quality: u8,
}

#[repr(C)]
struct GetNetworksToken {
    event: uefi_raw::Event,
    status: Status,
    data: *mut GetNetworksData,
    result: *mut u8,
}

#[repr(C)]
struct GetNetworksData {
    num_hidden: u32,
    hidden: [[u8; 33]; 0],
}

/// A visible network: name, signal quality 0 to 100.
pub fn wifi_scan() -> Result<Vec<(String, u8)>, String> {
    let hs = boot::find_handles::<Wifi>().map_err(|_| "No Wi-Fi adapter with a firmware driver was found. Most computers only offer Wi-Fi once their operating system is running.".to_string())?;
    let h = *hs.first().ok_or("No Wi-Fi adapter found.")?;
    // SAFETY: read-only use of the protocol.
    let mut w = unsafe { boot::open_protocol::<Wifi>(boot::OpenProtocolParams { handle: h, agent: boot::image_handle(), controller: None }, boot::OpenProtocolAttributes::GetProtocol) }.map_err(|_| "The Wi-Fi adapter is busy.".to_string())?;
    let ev = new_event().map_err(|_| "No event".to_string())?;
    let mut data = GetNetworksData { num_hidden: 0, hidden: [] };
    let mut tok = GetNetworksToken { event: ev.as_ptr(), status: Status::NOT_READY, data: &mut data, result: ptr::null_mut() };
    // SAFETY: token and data live through the wait.
    let st = unsafe { (w.0.get_networks)(&mut w.0, &mut tok) };
    if st != Status::SUCCESS {
        let _ = boot::close_event(ev);
        return Err(format!("The scan could not start ({st:?})."));
    }
    let mut t = 0;
    while unsafe { ptr::read_volatile(&tok.status) } == Status::NOT_READY && t < 10_000 {
        boot::stall(Duration::from_millis(1));
        t += 1;
    }
    let _ = boot::close_event(ev);
    if tok.status != Status::SUCCESS || tok.result.is_null() {
        return Err("The scan found nothing or timed out.".into());
    }
    // Result: UINT8 count followed by EFI_80211_NETWORK_DESCRIPTION entries (UEFI spec layout).
    let Some(res) = ptr::NonNull::new(tok.result) else {
        return Err("The scan found nothing.".into());
    };
    // SAFETY: `res` is a non-null pool block returned by the driver; it is only read through
    // references checked for alignment (`as_ref` requires it), the count is one byte and is capped,
    // and nothing is read past the capped number of entries.
    let out = unsafe {
        let n = (*res.as_ref() as usize).min(MAX_NETWORKS);
        let mut out = Vec::new();
        if let Some(first) = ptr::NonNull::new(res.as_ptr().add(8).cast::<NetDesc>()) {
            for i in 0..n {
                let Some(d) = ptr::NonNull::new(first.as_ptr().add(i)) else { break };
                let d: &NetDesc = d.as_ref();
                let len = (d.ssid_len as usize).min(32);
                out.push((String::from_utf8_lossy(&d.ssid[..len]).into_owned(), d.quality.min(100)));
            }
        }
        out
    };
    // SAFETY: `res` came from the firmware's pool allocator and is not used again.
    let _ = unsafe { boot::free_pool(res) };
    Ok(out)
}

pub fn bars(q: u8) -> &'static str {
    match q {
        0..=19 => "[.   ]",
        20..=44 => "[=.  ]",
        45..=69 => "[==. ]",
        70..=89 => "[=== ]",
        _ => "[====]",
    }
}

// ---------------------------------------------------------------- the app

pub fn app(ui: &mut super::Ui, me: &super::User) {
    use super::*;
    loop {
        let on = ui.tasks.iter().find(|t| t.name == "Web server").map_or(false, |t| t.on);
        let ip = ui.tasks.iter().find(|t| t.name == "Network status").map(|t| t.note.clone()).unwrap_or_default();
        let port = read_text(&format!("{DATA}\\server.txt")).trim().parse::<u16>().unwrap_or(8080);
        let tunnel = if browser::tunnel_on() { "On (browser traffic goes through your privacy relay)" } else { "Off" };
        let rows = vec![
            "Adapters and addresses".to_string(),
            "Change network settings (DHCP or fixed address)".to_string(),
            "Wi-Fi networks and signal".to_string(),
            "Test a connection".to_string(),
            format!("Web server for the Shared folder: {}", if on { format!("ON, port {port}") } else { "off".into() }),
            format!("Web server port: {port}"),
            format!("Privacy tunnel: {tunnel}"),
        ];
        let Some((row, b)) = list_w(ui, "Network and Servers", &format!("Network address: {}", if ip.is_empty() { "none" } else { &ip }), &rows, &["Open", "Close"], 900) else { return };
        if b != 0 {
            return;
        }
        let admin_only = |ui: &mut Ui| {
            notice(ui, "Servers", "Only an administrator can change this.");
        };
        match row {
            0 => {
                let n = nics();
                let mut t = String::new();
                for (i, x) in n.iter().enumerate() {
                    t += &format!("Adapter {}: {}  cable {}  address {}\n", i + 1, x.mac, if x.media { "connected" } else { "unplugged" }, nic_ip(x.handle));
                }
                if t.is_empty() {
                    t = "No network adapter was found by the firmware.".into();
                }
                notice(ui, "Adapters", &t);
            }
            1 => {
                if me.admin { network_form(ui, false) } else { admin_only(ui) }
            }
            2 => match wifi_scan() {
                Ok(v) if !v.is_empty() => {
                    let rows: Vec<String> = v.iter().map(|(n, q)| format!("{} {:>3}%  {}", bars(*q), q, n)).collect();
                    let _ = list(ui, "Wi-Fi networks", "Joining a network is not supported in this firmware environment.", &rows, &["Close"]);
                }
                Ok(_) => notice(ui, "Wi-Fi", "No networks found."),
                Err(e) => notice(ui, "Wi-Fi", &e),
            },
            3 => {
                let mut it = [text("Address to test (a website or IP)", "10.0.2.2"), btn("Test"), btn("Cancel")];
                if form(ui, "Test a connection", &mut it, "") == Some(1) {
                    let a = val(&it, 0);
                    let url = if a.starts_with("http") { a } else { format!("http://{a}/") };
                    let t0 = ui.now;
                    let msg = match http::get(&url, 4000) {
                        Ok(r) => format!("{url}\nAnswered: status {}. {} bytes.", r.status.0, r.body.len()),
                        Err(e) => format!("{url}\nNo answer: {e}"),
                    };
                    let _ = t0;
                    notice(ui, "Connection test", &msg);
                }
            }
            4 => {
                if !me.admin {
                    admin_only(ui);
                } else if let Some(t) = ui.tasks.iter_mut().find(|t| t.name == "Web server") {
                    if !t.on {
                        if ask(ui, "Web server", &format!("Share the Shared folder with everyone on the network at http://{}:{port}/ ? Anyone who can reach this computer can read those files. Nothing else is shared.", if ip.is_empty() { "this computer" } else { &ip }), "Turn on") {
                            if let Some(t) = ui.tasks.iter_mut().find(|t| t.name == "Web server") {
                                t.on = true;
                                t.next = 0;
                            }
                            ui.out.log("OSKIT_SERVER requested");
                        }
                    } else {
                        t.on = false;
                    }
                }
            }
            5 => {
                if !me.admin {
                    admin_only(ui);
                } else {
                    let mut it = [text("Port (1 to 65535)", &format!("{port}")), btn("Save"), btn("Cancel")];
                    if form(ui, "Web server port", &mut it, "") == Some(1) {
                        match val(&it, 0).trim().parse::<u16>() {
                            Ok(p) if p > 0 => {
                                write(&format!("{DATA}\\server.txt"), format!("{p}").as_bytes());
                                notice(ui, "Web server", "Saved. Turn the server off and on to use it.");
                            }
                            _ => notice(ui, "Web server", "That is not a valid port."),
                        }
                    }
                }
            }
            _ => notice(ui, "Privacy tunnel", "The tunnel covers the web browser only: pages are fetched by your privacy relay (see the Browser's Settings), so sites see the relay's address. It is not a system-wide VPN. Set it up from the OSKit app: Privacy relay."),
        }
    }
}
