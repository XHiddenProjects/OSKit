//! OSKit Browser: a private, text-first web browser. It fetches pages with the firmware's HTTP
//! stack, never loads images, scripts or third-party content, blocks known ad and tracking hosts,
//! strips tracking parameters, and keeps no history in private mode.
use super::*;
use super::ext;
use uefi_raw::protocol::network::http::HttpStatusCode;

const SETTINGS: &str = "\\oskit\\data\\browser.txt";
const BOOKMARKS: &str = "\\oskit\\data\\bookmarks.txt";
const HISTORY: &str = "\\oskit\\data\\history.txt";
const MAX_BODY: usize = 600_000;

/// Hosts (and their sub-domains) that are ads, trackers or fingerprinting.
const BLOCKED: &[&str] = &[
    "doubleclick.net", "googlesyndication.com", "googleadservices.com", "google-analytics.com", "googletagmanager.com", "googletagservices.com",
    "adservice.google.com", "facebook.net", "connect.facebook.net", "scorecardresearch.com", "quantserve.com", "taboola.com", "outbrain.com",
    "adnxs.com", "criteo.com", "criteo.net", "rubiconproject.com", "pubmatic.com", "openx.net", "amazon-adsystem.com", "hotjar.com", "mixpanel.com",
    "segment.io", "segment.com", "amplitude.com", "fullstory.com", "crazyegg.com", "moatads.com", "adsrvr.org", "casalemedia.com", "yieldmo.com",
    "ads.twitter.com", "analytics.twitter.com", "ads.linkedin.com", "bat.bing.com", "clarity.ms", "yandex.ru/metrika", "mc.yandex.ru", "adform.net",
    "smartadserver.com", "advertising.com", "zedo.com", "chartbeat.com", "newrelic.com", "branch.io", "appsflyer.com", "adjust.com",
];

const TRACKING: &[&str] = &["utm_source", "utm_medium", "utm_campaign", "utm_term", "utm_content", "utm_id", "fbclid", "gclid", "dclid", "msclkid", "mc_eid", "mc_cid", "igshid", "yclid", "_hsenc", "_hsmi", "ref_src", "twclid"];

struct Opts {
    home: String,
    search: usize,
    block: bool,
    strip: bool,
    https_only: bool,
    private: bool,
    relay: String,
    use_relay: bool,
    token: String,
    country: String,
    backup: String,
}

const ENGINES: [(&str, &str); 3] = [("DuckDuckGo", "https://html.duckduckgo.com/html/?q="), ("Startpage", "https://www.startpage.com/do/search?q="), ("Wikipedia", "https://en.wikipedia.org/w/index.php?search=")];

/// First-start privacy choices.
pub fn set_defaults(block: bool, strip: bool, private: bool) {
    let mut o = load_opts();
    o.block = block;
    o.strip = strip;
    o.private = private;
    save_opts(&o);
}

fn load_opts() -> Opts {
    let c = Config::parse(read_text(SETTINGS).as_bytes());
    Opts { home: c.str("home", "about:start").to_string(), search: c.num("search", 0) as usize % ENGINES.len(), block: c.num("block", 1) == 1, strip: c.num("strip", 1) == 1, https_only: c.num("https_only", 0) == 1, private: c.num("private", 0) == 1, relay: c.str("relay", "").to_string(), use_relay: c.num("use_relay", 0) == 1, token: c.str("token", "").to_string(), country: c.str("country", "").to_string(), backup: c.str("backup", "").to_string() }
}

fn save_opts(o: &Opts) {
    let t = format!("home={}\nsearch={}\nblock={}\nstrip={}\nhttps_only={}\nprivate={}\nrelay={}\nuse_relay={}\ntoken={}\ncountry={}\nbackup={}\n", o.home, o.search, o.block as u8, o.strip as u8, o.https_only as u8, o.private as u8, o.relay, o.use_relay as u8, o.token, o.country, o.backup);
    write(SETTINGS, t.as_bytes());
}

fn enc(t: &str) -> String {
    let mut q = String::new();
    for b in t.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
            q.push(b as char);
        } else {
            q.push_str(&format!("%{b:02X}"));
        }
    }
    q
}

/// Addresses on this computer or this network: these are never sent through the relay.
fn is_local(host: &str) -> bool {
    let h = host.to_lowercase();
    if !h.contains('.') || h.ends_with(".local") || h.ends_with(".lan") || h.ends_with(".home") || h.ends_with(".internal") {
        return true;
    }
    let p: Vec<u32> = h.split('.').filter_map(|x| x.parse().ok()).collect();
    p.len() == 4 && (p[0] == 10 || p[0] == 127 || (p[0] == 192 && p[1] == 168) || (p[0] == 172 && (16..32).contains(&p[1])) || (p[0] == 169 && p[1] == 254))
}

fn host_of(url: &str) -> &str {
    url.split("://").nth(1).unwrap_or(url).split(['/', '?', '#']).next().unwrap_or("").split('@').last().unwrap_or("").split(':').next().unwrap_or("")
}

fn blocked_host(h: &str) -> bool {
    let h = h.to_lowercase();
    BLOCKED.iter().any(|b| !b.contains('/') && (h == *b || h.ends_with(&format!(".{b}")))) || ext::blocked(&h)
}

fn clean_url(url: &str) -> String {
    let (base, frag) = url.split_once('#').map(|(a, b)| (a, Some(b))).unwrap_or((url, None));
    let Some((path, q)) = base.split_once('?') else { return url.to_string() };
    let keep: Vec<&str> = q.split('&').filter(|kv| !TRACKING.contains(&kv.split('=').next().unwrap_or(""))).collect();
    let mut o = path.to_string();
    if !keep.is_empty() {
        o.push('?');
        o.push_str(&keep.join("&"));
    }
    if let Some(f) = frag {
        o.push('#');
        o.push_str(f);
    }
    o
}

fn normalize(input: &str, o: &Opts) -> String {
    let t = input.trim();
    if t.starts_with("http://") || t.starts_with("https://") {
        return t.to_string();
    }
    if !t.contains(' ') && t.contains('.') {
        return format!("{}://{t}", if o.https_only { "https" } else { "http" });
    }
    let mut q = String::new();
    for b in t.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
            q.push(b as char);
        } else if b == b' ' {
            q.push('+');
        } else {
            q.push_str(&format!("%{b:02X}"));
        }
    }
    format!("{}{q}", ENGINES[o.search].1)
}

fn resolve(base: &str, href: &str) -> String {
    let h = href.trim();
    if h.starts_with("http://") || h.starts_with("https://") {
        return h.to_string();
    }
    let scheme = base.split("://").next().unwrap_or("http");
    if let Some(r) = h.strip_prefix("//") {
        return format!("{scheme}://{r}");
    }
    let origin = format!("{scheme}://{}", base.split("://").nth(1).unwrap_or("").split('/').next().unwrap_or(""));
    if h.starts_with('/') {
        return format!("{origin}{h}");
    }
    let dir = match base.rfind('/') {
        Some(i) if i > scheme.len() + 2 => &base[..=i],
        _ => return format!("{origin}/{h}"),
    };
    format!("{dir}{h}")
}

struct Fetched {
    url: String,
    ctype: String,
    body: Vec<u8>,
    status: u16,
}


fn http_get(ui: &mut Ui, url: &str, o: &Opts) -> Result<Fetched, String> {
    let via_relay = o.use_relay && !o.relay.is_empty() && !is_local(host_of(url));
    if via_relay {
        // The main relay first, then the backup if it does not answer. Never a direct connection:
        // that would show your real address.
        let mut servers = vec![o.relay.clone()];
        if !o.backup.is_empty() {
            servers.push(o.backup.clone());
        }
        let mut last = String::new();
        for (n, srv) in servers.iter().enumerate() {
            let base = srv.trim_end_matches('/');
            let q = format!("{base}/fetch?url={}{}", enc(url), if o.token.is_empty() { String::new() } else { format!("&t={}", enc(&o.token)) })
                + &if o.country.is_empty() { String::new() } else { format!("&cc={}", enc(&o.country)) };
            ui.out.log(if n == 0 { "OSKIT_HTTP relay" } else { "OSKIT_HTTP backup-relay" });
            let r = match super::http::get(&q, MAX_BODY) {
                Ok(r) => r,
                Err(e) => {
                    last = e;
                    continue;
                }
            };
            let hdr = |n: &str| r.headers.iter().find(|h| h.0 == n).map(|h| h.1.clone());
            let code = if r.status == HttpStatusCode::STATUS_200_OK { 200 } else { r.status.0 as u16 };
            if code == 403 || code == 401 {
                return Err("The privacy relay refused the request (wrong token, or the site is blocked on the relay).".to_string());
            }
            if code == 502 || code == 503 {
                last = format!("The relay could not get the page ({}).", String::from_utf8_lossy(&r.body).chars().take(80).collect::<String>());
                continue;
            }
            let final_url = hdr("x-final-url").unwrap_or_else(|| url.to_string());
            return Ok(Fetched { url: final_url, ctype: hdr("content-type").unwrap_or_default().to_lowercase(), body: r.body, status: code });
        }
        return Err(format!("{last}{}", if servers.len() > 1 { " (the backup relay failed too)" } else { "" }));
    }
    let mut url = url.to_string();
    for _ in 0..6 {
        if url.split("://").nth(1).map_or(false, |r| !r.contains('/')) {
            url.push('/');
        }
        ui.out.log("OSKIT_HTTP get");
        let r = super::http::get(&url, MAX_BODY)?;
        let hdr = |n: &str| r.headers.iter().find(|h| h.0 == n).map(|h| h.1.clone());
        let status = r.status;
        if matches!(status, HttpStatusCode::STATUS_301_MOVED_PERMANENTLY | HttpStatusCode::STATUS_302_FOUND | HttpStatusCode::STATUS_303_SEE_OTHER | HttpStatusCode::STATUS_307_TEMPORARY_REDIRECT | HttpStatusCode::STATUS_308_PERMANENT_REDIRECT) {
            if let Some(l) = hdr("location") {
                url = resolve(&url, &l);
                continue;
            }
        }
        let code = if status == HttpStatusCode::STATUS_200_OK { 200 } else { status.0 as u16 };
        return Ok(Fetched { url, ctype: hdr("content-type").unwrap_or_default().to_lowercase(), body: r.body, status: code });
    }
    Err("Too many redirects.".to_string())
}

fn entity(s: &str) -> Option<char> {
    Some(match s {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" => '\'',
        "nbsp" => ' ',
        "copy" => '\u{a9}',
        "hellip" => '.',
        "mdash" | "ndash" => '-',
        "rsquo" | "lsquo" => '\'',
        "ldquo" | "rdquo" => '"',
        _ => {
            let n = s.strip_prefix('#')?;
            let v = if let Some(h) = n.strip_prefix(['x', 'X']) { u32::from_str_radix(h, 16).ok()? } else { n.parse().ok()? };
            char::from_u32(v)?
        }
    })
}

struct Page {
    url: String,
    title: String,
    lines: Vec<String>,
    links: Vec<String>,
    blocked: usize,
    secure: bool,
}

fn attr(tag: &str, name: &str) -> Option<String> {
    let low = tag.to_lowercase();
    let i = low.find(&format!("{name}="))? + name.len() + 1;
    let rest = &tag[i..];
    let (q, body) = match rest.chars().next()? {
        c @ ('"' | '\'') => (Some(c), &rest[1..]),
        _ => (None, rest),
    };
    let end = match q {
        Some(c) => body.find(c)?,
        None => body.find([' ', '>']).unwrap_or(body.len()),
    };
    Some(body[..end].to_string())
}

fn render(html: &str, url: &str, cols: usize, o: &Opts) -> Page {
    let mut title = String::new();
    let mut links: Vec<String> = Vec::new();
    let mut blocked = 0;
    let mut out = String::new();
    let mut i = 0;
    let b = html.as_bytes();
    let mut skip: Option<&str> = None;
    let mut in_title = false;
    let mut upper = false;
    let mut pre = false;
    let mut open_links: Vec<Option<usize>> = Vec::new();
    while i < b.len() {
        if b[i] == b'<' {
            if html[i..].starts_with("<!--") {
                i = html[i..].find("-->").map(|e| i + e + 3).unwrap_or(b.len());
                continue;
            }
            let Some(e) = html[i..].find('>') else { break };
            let tag = &html[i + 1..i + e];
            i += e + 1;
            let name = tag.trim_start_matches('/').split(|c: char| c.is_whitespace() || c == '/').next().unwrap_or("").to_lowercase();
            let closing = tag.starts_with('/');
            if let Some(s) = skip {
                if closing && name == s {
                    skip = None;
                }
                continue;
            }
            match name.as_str() {
                "script" | "style" | "noscript" | "svg" | "iframe" | "template" | "head" if !closing => {
                    if name == "script" || name == "iframe" {
                        blocked += 1;
                    }
                    if name != "head" {
                        skip = Some(match name.as_str() { "script" => "script", "style" => "style", "noscript" => "noscript", "svg" => "svg", "iframe" => "iframe", _ => "template" });
                    }
                }
                "title" => in_title = !closing,
                "br" | "tr" => out.push('\n'),
                "p" | "div" | "section" | "article" | "header" | "footer" | "nav" | "ul" | "ol" | "table" | "blockquote" | "form" | "pre" | "hr" | "main" => {
                    out.push_str("\n\n");
                    if name == "pre" {
                        pre = !closing;
                    }
                    if name == "hr" {
                        out.push_str("--------------------\n");
                    }
                }
                "li" if !closing => out.push_str("\n * "),
                "h1" | "h2" | "h3" | "h4" => {
                    out.push_str("\n\n");
                    upper = !closing && name != "h3" && name != "h4";
                    if !closing {
                        out.push_str(if name == "h1" { "# " } else { "## " });
                    }
                }
                "a" if !closing => {
                    if let Some(h) = attr(tag, "href") {
                        if !h.starts_with('#') && !h.starts_with("javascript:") && !h.starts_with("mailto:") {
                            let full = resolve(url, &h);
                            if o.block && blocked_host(host_of(&full)) {
                                blocked += 1;
                                open_links.push(None);
                            } else {
                                links.push(if o.strip { clean_url(&full) } else { full });
                                open_links.push(Some(links.len()));
                            }
                        } else {
                            open_links.push(None);
                        }
                    } else {
                        open_links.push(None);
                    }
                }
                "a" => {
                    if let Some(Some(n)) = open_links.pop() {
                        out.push_str(&format!(" [{n}]"));
                    }
                }
                "img" => {
                    blocked += 1;
                    if let Some(a) = attr(tag, "alt") {
                        if !a.is_empty() {
                            out.push_str(&format!("[image: {a}]"));
                        }
                    }
                }
                _ => {}
            }
            continue;
        }
        if skip.is_some() {
            i += html[i..].find('<').unwrap_or(b.len() - i).max(1);
            continue;
        }
        let end = html[i..].find('<').map(|e| i + e).unwrap_or(b.len());
        let mut chunk = String::new();
        let t = &html[i..end];
        let mut it = t.char_indices().peekable();
        while let Some((j, c)) = it.next() {
            if c == '&' {
                if let Some(semi) = t[j..].find(';').filter(|s| *s <= 10) {
                    if let Some(ch) = entity(&t[j + 1..j + semi]) {
                        chunk.push(ch);
                        while it.peek().map_or(false, |(k, _)| *k <= j + semi) {
                            it.next();
                        }
                        continue;
                    }
                }
            }
            chunk.push(c);
        }
        if in_title {
            title.push_str(chunk.trim());
        } else if pre {
            out.push_str(&chunk);
        } else {
            let mut last_space = out.ends_with(' ') || out.ends_with('\n') || out.is_empty();
            for c in chunk.chars() {
                if c.is_whitespace() {
                    if !last_space {
                        out.push(' ');
                        last_space = true;
                    }
                } else {
                    let c = if c.is_ascii() { if upper { c.to_ascii_uppercase() } else { c } } else { '?' };
                    out.push(c);
                    last_space = false;
                }
            }
        }
        i = end;
    }
    // Wrap, dropping the link marker bytes (links stay numbered as [n] after their text).
    let mut lines: Vec<String> = Vec::new();
    let mut blank = 0;
    for para in out.split('\n') {
        let para = para.trim_end();
        if para.trim().is_empty() {
            blank += 1;
            if blank <= 1 && !lines.is_empty() {
                lines.push(String::new());
            }
            continue;
        }
        blank = 0;
        let indent = if para.trim_start().starts_with("* ") { "   " } else { "" };
        let mut cur = String::new();
        for w in para.trim_start().split(' ') {
            if cur.len() + w.len() + 1 > cols && !cur.is_empty() {
                lines.push(core::mem::take(&mut cur));
                cur.push_str(indent);
            }
            if !cur.is_empty() && !cur.ends_with(' ') {
                cur.push(' ');
            }
            cur.push_str(w);
        }
        lines.push(cur);
    }
    Page { url: url.to_string(), title: if title.is_empty() { host_of(url).to_string() } else { title }, lines, links, blocked, secure: url.starts_with("https://") }
}

/// The built-in start page: works with no network, and explains what the browser can reach.
fn start_page(o: &Opts) -> Page {
    let mut lines: Vec<String> = Vec::new();
    let mut links: Vec<String> = Vec::new();
    let mut add = |lines: &mut Vec<String>, text: &str, url: &str| {
        links.push(url.to_string());
        lines.push(format!("  {text} [{}]", links.len()));
    };
    lines.push("Welcome to the OSKit browser.".into());
    lines.push("Private by design: no scripts, no cookies, no trackers, no third-party content.".into());
    lines.push(String::new());
    lines.push("Try a site (type its number, or use Menu > Go to address):".into());
    add(&mut lines, "Example page", "http://example.com/");
    add(&mut lines, "NeverSSL (a plain test page)", "http://neverssl.com/");
    add(&mut lines, "The first website ever made", "http://info.cern.ch/");
    lines.push(String::new());
    lines.push("Sites on your own network work too, for example 10.0.2.2 on the computer running this VM.".into());
    lines.push(String::new());
    if o.use_relay && !o.relay.is_empty() {
        lines.push("Privacy relay: ON. HTTPS sites such as https://google.com work through it.".into());
    } else {
        lines.push("HTTPS sites (https://google.com and most of the web) need either TLS support in this".into());
        lines.push("computer's firmware, or the privacy relay: start it in the OSKit app (Privacy relay page),".into());
        lines.push("then enter its address in Menu > Settings and privacy and turn Hide my IP on.".into());
    }
    Page { url: "about:start".into(), title: "Start".into(), lines, links, blocked: 0, secure: true }
}

fn load(ui: &mut Ui, url: &str, o: &Opts, user: &str) -> Option<Page> {
    if url == "about:start" {
        return Some(start_page(o));
    }
    let mut url = if o.strip { clean_url(url) } else { url.to_string() };
    if o.https_only && url.starts_with("http://") {
        url = url.replacen("http://", "https://", 1);
    }
    if o.block && blocked_host(host_of(&url)) {
        notice(ui, "Blocked", &format!("{} is a known ad or tracking site. Turn off blocking in Browser settings to open it.", host_of(&url)));
        return None;
    }
    let (w, h) = ui.size();
    {
        ui.wallpaper();
        let (x, y, _) = ui.centered_card("Loading", 3, 700);
        ui.s().text_at(&format!("Connecting to {}", host_of(&url)), x + 30, y, 1, 0xffffff);
        ui.s().present();
    }
    let _ = h;
    match http_get(ui, &url, o) {
        Err(e) => {
            let hint = if url.starts_with("https://") && !(o.use_relay && !o.relay.is_empty()) {
                "\n\nWhat to do: this firmware cannot open HTTPS sites by itself. Start the privacy relay in the OSKit app (Privacy relay page) and enter its address in Menu > Settings and privacy. Plain http:// sites and sites on your network work without it."
            } else {
                ""
            };
            notice(ui, "Page not loaded", &format!("{e}{hint}"));
            None
        }
        Ok(f) => {
            let cols = (w.saturating_sub(120) / CW).clamp(40, 200);
            let final_url = if o.strip { clean_url(&f.url) } else { f.url.clone() };
            if f.ctype.contains("html") || f.ctype.contains("text/plain") || f.ctype.is_empty() {
                let text = String::from_utf8_lossy(&f.body).into_owned();
                let mut p = if f.ctype.contains("text/plain") { Page { url: final_url.clone(), title: host_of(&final_url).to_string(), lines: text.lines().map(|l| l.to_string()).collect(), links: Vec::new(), blocked: 0, secure: final_url.starts_with("https://") } } else { render(&text, &final_url, cols, o) };
                if o.use_relay && !o.relay.is_empty() && !o.relay.starts_with("https") && !is_local(host_of(&url)) {
                    p.secure = false;
                }
                ext::filter_lines(&mut p.lines);
                if f.status >= 400 {
                    p.lines.insert(0, format!("The site answered with error {}.", f.status));
                }
                if !o.private {
                    let mut hst = read_text(HISTORY);
                    hst.push_str(&format!("{}|{}|{}\n", final_url, p.title.replace('|', " "), user));
                    let keep: Vec<&str> = hst.lines().collect();
                    let from = keep.len().saturating_sub(300);
                    write(HISTORY, (keep[from..].join("\n") + "\n").as_bytes());
                }
                Some(p)
            } else {
                download(ui, &final_url, &f, user);
                None
            }
        }
    }
}

fn download(ui: &mut Ui, url: &str, f: &Fetched, user: &str) {
    let dir = format!("{FILES}\\Users\\{user}\\Downloads");
    make_dir(&dir);
    let raw = url.split(['?', '#']).next().unwrap_or("").rsplit('/').next().unwrap_or("");
    let base = ok_name(raw).unwrap_or_else(|| "download".to_string());
    let name = unique(&dir, &base);
    if !ask(ui, "Download", &format!("Save {} ({}) to your Downloads folder?\n{}", name, size_text(f.body.len() as u64), host_of(url)), "Save") {
        return;
    }
    let path = join(&dir, &name);
    if write(&path, &f.body) {
        set_perm(&path, user, 6, 0, false);
        notice(ui, "Download finished", &format!("Saved as {name} in Downloads (open Files > Downloads). Programs you download are never run automatically."));
    } else {
        notice(ui, "Download", "The file could not be saved.");
    }
}

fn page_view(ui: &mut Ui, p: &Page, top: usize, o: &Opts, can_back: bool, can_fwd: bool) {
    let (w, h) = ui.size();
    ui.wallpaper();
    let (acc, tc, win) = (ui.accent(), ui.text_col(), ui.win_col());
    let (x, y, cw, ch) = (20, 20, w.saturating_sub(40), h.saturating_sub(40));
    ui.card(x, y, cw, ch);
    // Toolbar buttons
    let mut bx = x + 16;
    for (i, (l, on)) in [("<", can_back), (">", can_fwd), ("R", true), ("H", true), ("Menu", true)].iter().enumerate() {
        let bw = l.chars().count() * CW + 20;
        ui.hit(bx, y + 12, bw, 30, K::Btn(i), K::None);
        ui.s().round_rect(bx, y + 12, bw, 30, 8, if *on { 0x2a3140 } else { 0x161b26 });
        ui.s().text_at(l, bx + 10, y + 20, 1, if *on { tc } else { 0x6b7280 });
        bx += bw + 8;
    }
    let addr_w = cw.saturating_sub(bx - x + 16);
    ui.hit(bx, y + 12, addr_w, 30, K::Btn(5), K::None);
    ui.s().round_rect(bx, y + 12, addr_w, 30, 15, 0x161b26);
    let lock = if p.secure { "[secure]" } else { "[not secure]" };
    ui.s().text_at(lock, bx + 14, y + 20, 1, if p.secure { 0x4ade80 } else { 0xfbbf24 });
    let mut shown = p.url.clone();
    let room = (addr_w / CW).saturating_sub(lock.len() + 4);
    if shown.len() > room {
        shown.truncate(room);
    }
    ui.s().text_at(&shown, bx + 14 + (lock.len() + 1) * CW, y + 20, 1, tc);
    ui.s().text_at(&p.title, x + 24, y + 56, 2, acc);
    let rows = (ch.saturating_sub(130)) / 20;
    let mut ty = y + 92;
    for l in p.lines.iter().skip(top).take(rows) {
        ui.s().text_at(l, x + 24, ty, 1, tc);
        ty += 20;
    }
    let _ = win;
    let status = format!("{} blocked (ads/trackers/scripts/images)   {} links   {}{}  Up/Down scroll, Left/Right page, Enter menu, number = open link, Esc exit", p.blocked, p.links.len(), if o.private { "PRIVATE  " } else { "" }, if o.https_only { "HTTPS-only  " } else { "" });
    let mut st = status;
    st.truncate((cw / CW).saturating_sub(4));
    ui.s().text_at(&st, x + 24, y + ch - 30, 1, 0x9aa4b2);
    ui.s().present();
}

pub fn run(ui: &mut Ui, user: &str) {
    let mut o = load_opts();
    let mut back: Vec<String> = Vec::new();
    let mut fwd: Vec<String> = Vec::new();
    let mut cur: Option<Page> = None;
    let home = o.home.clone();
    cur = load(ui, &home, &o, user).or(cur);
    let mut top = 0usize;
    let mut typed = String::new();
    loop {
        let rows = |ui: &mut Ui| ui.size().1.saturating_sub(170) / 20;
        let page = cur.get_or_insert_with(|| Page { url: "about:blank".into(), title: "OSKit Browser".into(), lines: vec!["Press Enter for the menu, then choose \"Go to address\".".into(), String::new(), "Private by default: no scripts, no images, no third-party content, ad and tracker hosts blocked, tracking links cleaned.".into()], links: Vec::new(), blocked: 0, secure: false });
        let _ = page;
        let p = cur.as_ref().unwrap();
        page_view(ui, p, top, &o, !back.is_empty(), !fwd.is_empty());
        let r = rows(ui);
        let maxtop = p.lines.len().saturating_sub(r);
        let k = ui.key();
        let mut action: Option<usize> = None;
        match k {
            K::Up => top = top.saturating_sub(1),
            K::Down => top = (top + 1).min(maxtop),
            K::Left => top = top.saturating_sub(r),
            K::Right => top = (top + r).min(maxtop),
            K::Esc => return,
            K::Enter => action = Some(4),
            K::Btn(i) => action = Some(i),
            K::Char(c) if c.is_ascii_digit() => typed.push(c),
            _ => {}
        }
        if !typed.is_empty() && !matches!(k, K::Char(_)) {
            typed.clear();
        }
        if !typed.is_empty() {
            let n: usize = typed.parse().unwrap_or(0);
            if n >= 1 && n <= p.links.len() && (n * 10 > p.links.len()) {
                let url = p.links[n - 1].clone();
                typed.clear();
                fwd.clear();
                back.push(p.url.clone());
                if let Some(np) = load(ui, &url, &o, user) {
                    cur = Some(np);
                    top = 0;
                } else {
                    back.pop();
                }
                continue;
            } else if typed.len() >= 4 {
                typed.clear();
            }
        }
        let Some(a) = action else { continue };
        let here = cur.as_ref().map(|p| p.url.clone()).unwrap_or_default();
        match a {
            0 => {
                if let Some(u) = back.pop() {
                    fwd.push(here);
                    if let Some(np) = load(ui, &u, &o, user) {
                        cur = Some(np);
                        top = 0;
                    }
                }
            }
            1 => {
                if let Some(u) = fwd.pop() {
                    back.push(here);
                    if let Some(np) = load(ui, &u, &o, user) {
                        cur = Some(np);
                        top = 0;
                    }
                }
            }
            2 => {
                if let Some(np) = load(ui, &here, &o, user) {
                    cur = Some(np);
                }
            }
            3 => {
                let hm = o.home.clone();
                back.push(here);
                if let Some(np) = load(ui, &hm, &o, user) {
                    cur = Some(np);
                    top = 0;
                } else {
                    back.pop();
                }
            }
            5 => go_to(ui, &o, user, &mut cur, &mut back, &mut fwd, &mut top),
            _ => {
                let rows_m = ["Go to address or search".to_string(), "Follow a link by number".to_string(), "Bookmark this page".to_string(), "Bookmarks".to_string(), "History".to_string(), "Downloads folder".to_string(), "Page information".to_string(), "Save page text to Downloads".to_string(), "Extensions (store)".to_string(), "Assistant: summarise or ask".to_string(), "Settings and privacy".to_string(), "Exit the browser".to_string()];
                let Some((r, 0)) = list(ui, "Browser menu", if o.private { "Private mode is on" } else { "Menu" }, &rows_m, &["Choose", "Back"]) else { continue };
                match r {
                    0 => go_to(ui, &o, user, &mut cur, &mut back, &mut fwd, &mut top),
                    1 => {
                        let mut it = [text("Link number", ""), btn("Open")];
                        if form(ui, "Follow a link", &mut it, "") == Some(1) {
                            let n: usize = val(&it, 0).trim().parse().unwrap_or(0);
                            let url = cur.as_ref().and_then(|p| p.links.get(n.wrapping_sub(1)).cloned());
                            if let Some(url) = url {
                                back.push(here.clone());
                                fwd.clear();
                                if let Some(np) = load(ui, &url, &o, user) {
                                    cur = Some(np);
                                    top = 0;
                                } else {
                                    back.pop();
                                }
                            } else {
                                notice(ui, "Follow a link", "There is no link with that number.");
                            }
                        }
                    }
                    2 => {
                        if let Some(p) = cur.as_ref().filter(|p| p.url != "about:blank") {
                            let mut b = read_text(BOOKMARKS);
                            b.push_str(&format!("{}|{}|{}\n", p.url, p.title.replace('|', " "), user));
                            write(BOOKMARKS, b.as_bytes());
                            notice(ui, "Bookmarks", "Bookmarked.");
                        }
                    }
                    3 | 4 => {
                        let file = if r == 3 { BOOKMARKS } else { HISTORY };
                        let t = read_text(file);
                        let items: Vec<(String, String)> = t.lines().filter_map(|l| { let p: Vec<&str> = l.split('|').collect(); (p.len() == 3 && p[2] == user).then(|| (p[0].to_string(), p[1].to_string())) }).rev().collect();
                        let names: Vec<String> = items.iter().map(|i| format!("{:<30} {}", i.1.chars().take(30).collect::<String>(), i.0)).collect();
                        let title = if r == 3 { "Bookmarks" } else { "History" };
                        match list(ui, title, if r == 4 { "Pages you visited (not saved in private mode)" } else { "Your saved pages" }, &names, &["Open", "Delete", "Clear all", "Close"]) {
                            Some((i, 0)) if i < items.len() => {
                                back.push(here.clone());
                                if let Some(np) = load(ui, &items[i].0, &o, user) {
                                    cur = Some(np);
                                    top = 0;
                                } else {
                                    back.pop();
                                }
                            }
                            Some((i, 1)) if i < items.len() => {
                                let keep: String = t.lines().filter(|l| !(l.starts_with(&format!("{}|", items[i].0)) && l.ends_with(&format!("|{user}")))).map(|l| format!("{l}\n")).collect();
                                write(file, keep.as_bytes());
                            }
                            Some((_, 2)) => {
                                if ask(ui, title, "Remove all of your entries?", "Clear") {
                                    let keep: String = t.lines().filter(|l| !l.ends_with(&format!("|{user}"))).map(|l| format!("{l}\n")).collect();
                                    write(file, keep.as_bytes());
                                }
                            }
                            _ => {}
                        }
                    }
                    5 => {
                        let dir = format!("{FILES}\\Users\\{user}\\Downloads");
                        make_dir(&dir);
                        let names: Vec<String> = entries(&dir).iter().map(|e| format!("{:<30}{}", e.name, size_text(e.size))).collect();
                        list(ui, "Downloads", "Open Files > Downloads to run or move them", &names, &["Close"]);
                    }
                    6 => {
                        if let Some(p) = cur.as_ref() {
                            let hosts: Vec<String> = { let mut h: Vec<String> = p.links.iter().map(|l| host_of(l).to_string()).collect(); h.sort(); h.dedup(); h };
                            let third = hosts.iter().filter(|h| h.as_str() != host_of(&p.url)).count();
                            let msg = format!("{}\nConnection: {}\nBlocked: {} (ads, trackers, scripts, images, frames)\nLinks: {} to {} other sites\nYour IP address: {}\nCookies: none are ever stored\nScripts and third-party content: never loaded", p.url, if p.secure { "encrypted (HTTPS)" } else { "NOT encrypted (HTTP) - others on the network can read this page" }, p.blocked, p.links.len(), third, if o.use_relay && !o.relay.is_empty() && !is_local(host_of(&p.url)) { "hidden from the site by your privacy relay (the relay can see this page)" } else { "visible to the site (direct connection)" });
                            notice(ui, "Page information", &msg);
                        }
                    }
                    7 => {
                        if let Some(p) = cur.as_ref() {
                            let dir = format!("{FILES}\\Users\\{user}\\Downloads");
                            make_dir(&dir);
                            let n = unique(&dir, &format!("{}.txt", ok_name(&p.title.chars().take(30).collect::<String>()).unwrap_or_else(|| "page".into())));
                            let path = join(&dir, &n);
                            if write(&path, p.lines.join("\n").as_bytes()) {
                                set_perm(&path, user, 6, 0, false);
                                notice(ui, "Saved", &format!("Saved as {n} in Downloads."));
                            }
                        }
                    }
                    8 => ext::store(ui),
                    9 => {
                        if let Some(p) = cur.as_ref() {
                            ext::assistant(ui, &p.title, &p.lines);
                        } else {
                            notice(ui, "Assistant", "Open a page first.");
                        }
                    }
                    10 => settings(ui, &mut o, user),
                    _ => return,
                }
            }
        }
    }
}

fn go_to(ui: &mut Ui, o: &Opts, user: &str, cur: &mut Option<Page>, back: &mut Vec<String>, fwd: &mut Vec<String>, top: &mut usize) {
    let mut it = [text("Address or search", ""), btn("Go")];
    if form(ui, "Go to", &mut it, "Type a web address, or words to search with your search engine.") == Some(1) {
        let input = val(&it, 0);
        if input.trim().is_empty() {
            return;
        }
        let url = normalize(&input, o);
        let here = cur.as_ref().map(|p| p.url.clone()).unwrap_or_default();
        if let Some(np) = load(ui, &url, o, user) {
            if !here.is_empty() && here != "about:blank" {
                back.push(here);
            }
            fwd.clear();
            *cur = Some(np);
            *top = 0;
        }
    }
}

fn settings(ui: &mut Ui, o: &mut Opts, user: &str) {
    let engines: Vec<&str> = ENGINES.iter().map(|e| e.0).collect();
    let onoff = ["On", "Off"];
    let mut it = vec![
        text("Home page", &o.home),
        pick("Search engine", &engines, o.search),
        pick("Block ad and tracker sites", &onoff, if o.block { 0 } else { 1 }),
        pick("Clean tracking links", &onoff, if o.strip { 0 } else { 1 }),
        pick("HTTPS-only mode", &onoff, if o.https_only { 0 } else { 1 }),
        pick("Private mode (no history)", &onoff, if o.private { 0 } else { 1 }),
        text("Privacy relay address", &o.relay),
        pick("Hide my IP (use the relay)", &onoff, if o.use_relay { 0 } else { 1 }),
        text("Relay token (if it needs one)", &o.token),
        text("Exit country code, like de, jp, us (blank = any)", &o.country),
        text("Backup relay (tried if the first fails; blank = none)", &o.backup),
        btn("Save"),
        btn("Clear history and bookmarks"),
        btn("Cancel"),
    ];
    match form(ui, "Browser settings", &mut it, "Scripts, images, cookies and third-party content are never loaded; that is not a setting.") {
        Some(11) => {
            let h = val(&it, 0);
            o.home = if h.starts_with("http") || h == "about:start" { h } else { o.home.clone() };
            o.search = sel_of(&it, 1);
            o.block = sel_of(&it, 2) == 0;
            o.strip = sel_of(&it, 3) == 0;
            o.https_only = sel_of(&it, 4) == 0;
            o.private = sel_of(&it, 5) == 0;
            o.relay = val(&it, 6).trim().to_string();
            o.use_relay = sel_of(&it, 7) == 0;
            o.token = val(&it, 8).trim().to_string();
            o.country = val(&it, 9).trim().to_ascii_lowercase().chars().filter(|c| c.is_ascii_lowercase()).take(2).collect();
            o.backup = val(&it, 10).trim().to_string();
            if !o.backup.is_empty() && !o.backup.starts_with("http") {
                o.backup = format!("http://{}", o.backup);
            }
            if !o.relay.is_empty() && !o.relay.starts_with("http") {
                o.relay = format!("http://{}", o.relay);
            }
            if o.use_relay && o.relay.is_empty() {
                o.use_relay = false;
                notice(ui, "Privacy relay", "Type the relay address first, then turn \"Hide my IP\" on.");
            }
            save_opts(o);
        }
        Some(12) => {
            for f in [HISTORY, BOOKMARKS] {
                let keep: String = read_text(f).lines().filter(|l| !l.ends_with(&format!("|{user}"))).map(|l| format!("{l}\n")).collect();
                write(f, keep.as_bytes());
            }
            notice(ui, "Browser", "History and bookmarks were cleared.");
        }
        _ => {}
    }
}

/// True when the browser sends pages through the privacy relay.
pub fn tunnel_on() -> bool {
    let o = load_opts();
    o.use_relay && !o.relay.is_empty()
}
