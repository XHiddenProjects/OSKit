//! A small HTTP client over the firmware's HTTP protocol, with a fresh local port for every
//! request (so back-to-back requests never reuse a connection) and a time limit on every wait.
use alloc::{string::String, vec, vec::Vec};
use core::{ffi::{c_char, c_void, CStr}, ptr::NonNull, time::Duration};
use uefi::boot::{self, ScopedProtocol};
use uefi::prelude::*;
use uefi::proto::network::http::{Http, HttpBinding};
use uefi_raw::protocol::network::http::{HttpAccessPoint, HttpConfigData, HttpHeader, HttpMessage, HttpMethod, HttpRequestData, HttpResponseData, HttpStatusCode, HttpToken, HttpV4AccessPoint, HttpVersion};

pub struct Response {
    pub status: HttpStatusCode,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

struct Client {
    child: Handle,
    binding: ScopedProtocol<HttpBinding>,
    http: Option<ScopedProtocol<Http>>,
}

static mut PORT: u16 = 0;

impl Client {
    fn new(nic: Handle) -> uefi::Result<Client> {
        // SAFETY: the service binding stays installed for as long as the network stack is up.
        let mut binding = unsafe { boot::open_protocol::<HttpBinding>(boot::OpenProtocolParams { handle: nic, agent: boot::image_handle(), controller: None }, boot::OpenProtocolAttributes::GetProtocol)? };
        let child = binding.create_child()?;
        // SAFETY: closed in Drop before the child is destroyed.
        let http = unsafe { boot::open_protocol::<Http>(boot::OpenProtocolParams { handle: child, agent: boot::image_handle(), controller: None }, boot::OpenProtocolAttributes::GetProtocol) };
        let http = match http {
            Ok(h) => h,
            Err(e) => {
                let _ = binding.destroy_child(child);
                return Err(e);
            }
        };
        let mut c = Client { child, binding, http: Some(http) };
        // A different local port for every request.
        let seed = uefi::runtime::get_time().map(|t| t.second() as u16 * 61 + t.nanosecond() as u16 / 1000).unwrap_or(7);
        // SAFETY: single-threaded firmware environment.
        let port = unsafe {
            PORT = PORT.wrapping_add(1 + seed % 97);
            30000 + (PORT % 20000)
        };
        let mut ip4 = HttpV4AccessPoint { use_default_addr: true.into(), local_port: port, ..Default::default() };
        let cfg = HttpConfigData { http_version: HttpVersion::HTTP_VERSION_11, time_out_millisec: 30_000, local_addr_is_ipv6: false.into(), access_point: HttpAccessPoint { ipv4_node: &mut ip4 } };
        c.http.as_mut().unwrap().configure(&cfg)?;
        Ok(c)
    }

    /// Waits for a token with a limit of about `secs` seconds.
    fn wait(&mut self, token: &mut HttpToken, secs: u64) -> uefi::Result<Status> {
        let http = self.http.as_mut().unwrap();
        let mut ms = 0u64;
        while token.status == Status::NOT_READY {
            http.poll()?;
            boot::stall(Duration::from_micros(500));
            ms += 1;
            if ms > secs * 2000 {
                let _ = http.cancel(token);
                return Err(Status::TIMEOUT.into());
            }
        }
        Ok(token.status)
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        self.http = None;
        let _ = self.binding.destroy_child(self.child);
    }
}

unsafe fn free_headers(msg: &HttpMessage) {
    let Some(headers) = NonNull::new(msg.header) else { return };
    for i in 0..msg.header_count {
        let h = unsafe { &*headers.as_ptr().add(i) };
        for f in [h.field_name, h.field_value] {
            if let Some(f) = NonNull::new(f.cast_mut()) {
                let _ = unsafe { boot::free_pool(f.cast()) };
            }
        }
    }
    let _ = unsafe { boot::free_pool(headers.cast()) };
}

/// GET `url` (http or https) and read up to `max` bytes of the body.
pub fn get(url: &str, max: usize) -> Result<Response, String> {
    let nics = boot::find_handles::<HttpBinding>().map_err(|_| String::from("This computer has no network stack for web pages."))?;
    if nics.is_empty() {
        return Err(String::from("No network adapter with web support was found. Check Settings > Network."));
    }
    let mut last = String::from("The page could not be reached.");
    for nic in nics {
        // A second try with a new connection helps when the first connection was dropped on the way.
        for _ in 0..2 {
            let mut c = match Client::new(nic) {
                Ok(c) => c,
                Err(e) => {
                    last = alloc::format!("Network not ready ({:?}).", e.status());
                    break;
                }
            };
            match one(&mut c, url, max) {
                Ok(r) => return Ok(r),
                Err(e) => last = e,
            }
            drop(c);
            boot::stall(Duration::from_millis(500));
        }
    }
    Err(last)
}

fn one(c: &mut Client, url: &str, max: usize) -> Result<Response, String> {
    let url16 = uefi::CString16::try_from(url).map_err(|_| String::from("That address has characters the system cannot send."))?;
    let host = url.split('/').nth(2).ok_or_else(|| String::from("That is not a web address."))?;
    let mut host_c = String::from(host);
    host_c.push('\0');
    let mut req = HttpRequestData { method: HttpMethod::GET, url: url16.as_ptr().cast::<u16>() };
    let mut hdrs = vec![
        HttpHeader { field_name: c"Host".as_ptr().cast(), field_value: host_c.as_ptr() },
        HttpHeader { field_name: c"User-Agent".as_ptr().cast(), field_value: c"Mozilla/5.0 (compatible; OSKit-Browser)".as_ptr().cast() },
        HttpHeader { field_name: c"DNT".as_ptr().cast(), field_value: c"1".as_ptr().cast() },
        HttpHeader { field_name: c"Sec-GPC".as_ptr().cast(), field_value: c"1".as_ptr().cast() },
        HttpHeader { field_name: c"Accept".as_ptr().cast(), field_value: c"text/html,text/plain,*/*;q=0.5".as_ptr().cast() },
        HttpHeader { field_name: c"Connection".as_ptr().cast(), field_value: c"close".as_ptr().cast() },
    ];
    let mut msg = HttpMessage::default();
    msg.data.request = &mut req;
    msg.header_count = hdrs.len();
    msg.header = hdrs.as_mut_ptr();
    let mut tok = HttpToken { status: Status::NOT_READY, message: &mut msg, ..Default::default() };
    c.http.as_mut().unwrap().request(&mut tok).map_err(|e| {
        if url.starts_with("https://") { alloc::format!("Secure (HTTPS) sites could not be opened ({:?}). This computer's firmware may not support HTTPS. Set up the privacy relay (Menu > Settings and privacy): it opens secure sites for you.", e.status()) } else { alloc::format!("The request failed ({:?}).", e.status()) }
    })?;
    let st = c.wait(&mut tok, 40).map_err(|e| alloc::format!("The site did not answer ({:?}).", e.status()))?;
    if st != Status::SUCCESS {
        return Err(alloc::format!("The request failed ({st:?})."));
    }
    // First part: status line, headers and the start of the body.
    let mut rsp = HttpResponseData { status_code: HttpStatusCode::STATUS_UNSUPPORTED };
    let mut buf = vec![0u8; 32 * 1024];
    let mut rmsg = HttpMessage::default();
    rmsg.data.response = &mut rsp;
    rmsg.body_length = buf.len();
    rmsg.body = buf.as_mut_ptr().cast::<c_void>();
    let mut rtok = HttpToken { status: Status::NOT_READY, message: &mut rmsg, ..Default::default() };
    c.http.as_mut().unwrap().response(&mut rtok).map_err(|e| alloc::format!("No answer ({:?}).", e.status()))?;
    let st = c.wait(&mut rtok, 40).map_err(|e| alloc::format!("The site did not answer ({:?}).", e.status()))?;
    if st != Status::SUCCESS && st != Status::HTTP_ERROR {
        // SAFETY: filled by the driver.
        unsafe { free_headers(&rmsg) };
        return Err(alloc::format!("No answer ({st:?})."));
    }
    let mut headers = Vec::new();
    for i in 0..rmsg.header_count {
        // SAFETY: the driver wrote header_count NUL-terminated pairs; freed right after.
        let (n, v) = unsafe { (CStr::from_ptr((*rmsg.header.add(i)).field_name.cast::<c_char>()), CStr::from_ptr((*rmsg.header.add(i)).field_value.cast::<c_char>())) };
        headers.push((String::from_utf8_lossy(n.to_bytes()).to_lowercase(), String::from_utf8_lossy(v.to_bytes()).into_owned()));
    }
    // SAFETY: filled by the driver.
    unsafe { free_headers(&rmsg) };
    let mut body = buf[..rmsg.body_length].to_vec();
    let want = headers.iter().find(|h| h.0 == "content-length").and_then(|h| h.1.trim().parse::<usize>().ok()).unwrap_or(usize::MAX).min(max);
    let mut rounds = 0;
    while body.len() < want && rounds < 100 {
        rounds += 1;
        let mut more = vec![0u8; 32 * 1024];
        let mut m = HttpMessage { body_length: more.len(), body: more.as_mut_ptr().cast::<c_void>(), ..Default::default() };
        let mut t = HttpToken { status: Status::NOT_READY, message: &mut m, ..Default::default() };
        if c.http.as_mut().unwrap().response(&mut t).is_err() {
            break;
        }
        match c.wait(&mut t, 10) {
            Ok(Status::SUCCESS) if m.body_length > 0 => body.extend_from_slice(&more[..m.body_length]),
            _ => break,
        }
    }
    Ok(Response { status: rsp.status_code, headers, body })
}
