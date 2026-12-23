//! Browser extensions (a small store of reviewed packs) and the on-device page assistant.
//!
//! Extensions here are data only: lists of sites to block and text filters. They never run
//! code, so an extension cannot spy on you. The assistant is a summariser that runs on this
//! computer; it is not a large language model and sends nothing anywhere.
use super::*;

struct Ext {
    id: &'static str,
    name: &'static str,
    about: &'static str,
    hosts: &'static [&'static str],
}

const CATALOG: &[Ext] = &[
    Ext { id: "social", name: "Social media blocker", about: "Blocks the big social networks, so embedded buttons and links to them are dropped.", hosts: &["facebook.com", "fb.com", "instagram.com", "twitter.com", "x.com", "tiktok.com", "snapchat.com", "linkedin.com", "pinterest.com", "reddit.com"] },
    Ext { id: "trackers+", name: "Extra tracker list", about: "More analytics, fingerprinting and ad-measurement hosts than the built-in list.", hosts: &["scorecardresearch.com", "quantserve.com", "chartbeat.com", "mixpanel.com", "hotjar.com", "fullstory.com", "mouseflow.com", "segment.io", "segment.com", "amplitude.com", "newrelic.com", "nr-data.net", "bugsnag.com", "sentry.io", "optimizely.com", "criteo.com", "taboola.com", "outbrain.com", "adnxs.com", "rubiconproject.com", "pubmatic.com", "openx.net", "moatads.com", "adsrvr.org", "bidswitch.net"] },
    Ext { id: "video", name: "Video site blocker", about: "Blocks video streaming sites (they cannot work in a text browser anyway).", hosts: &["youtube.com", "youtu.be", "vimeo.com", "twitch.tv", "netflix.com", "dailymotion.com"] },
    Ext { id: "cookies", name: "Cookie banner remover", about: "Hides lines of a page that are cookie or consent pop-up text.", hosts: &[] },
    Ext { id: "shorten", name: "Link shortener unmasker", about: "Blocks known link shorteners, which hide where a link goes.", hosts: &["bit.ly", "t.co", "tinyurl.com", "goo.gl", "ow.ly", "buff.ly", "is.gd", "rebrand.ly", "cutt.ly"] },
];

const FILE: &str = "\\oskit\\data\\ext.txt";
const DIR: &str = "\\oskit\\data\\ext";

fn enabled() -> Vec<String> {
    read_text(FILE).lines().map(|l| l.trim().to_string()).filter(|l| !l.is_empty()).collect()
}

fn save(v: &[String]) {
    write(FILE, v.join("\n").as_bytes());
}

fn custom() -> Vec<String> {
    entries(DIR).into_iter().filter(|e| !e.dir && e.name.ends_with(".txt")).map(|e| e.name).collect()
}

/// True if an enabled extension blocks this host.
pub fn blocked(host: &str) -> bool {
    let on = enabled();
    if on.is_empty() {
        return false;
    }
    let h = host.to_lowercase();
    let hit = |b: &str| h == b || h.ends_with(&format!(".{b}"));
    if CATALOG.iter().filter(|e| on.iter().any(|i| i == e.id)).any(|e| e.hosts.iter().any(|b| hit(b))) {
        return true;
    }
    for n in custom() {
        if on.iter().any(|i| i == &format!("file:{n}")) {
            let t = read_text(&format!("{DIR}\\{n}"));
            if t.lines().map(|l| l.trim().to_lowercase()).any(|l| !l.is_empty() && !l.starts_with('#') && hit(&l)) {
                return true;
            }
        }
    }
    false
}

/// Applies the text filters of enabled extensions.
pub fn filter_lines(lines: &mut Vec<String>) {
    if !enabled().iter().any(|i| i == "cookies") {
        return;
    }
    const PHRASES: &[&str] = &["we use cookies", "this site uses cookies", "this website uses cookies", "accept all cookies", "accept cookies", "cookie settings", "cookie preferences", "manage cookies", "cookie policy", "we value your privacy", "consent to the use of cookies"];
    lines.retain(|l| {
        let low = l.to_lowercase();
        !PHRASES.iter().any(|p| low.contains(p))
    });
}

pub fn store(ui: &mut Ui) {
    loop {
        let on = enabled();
        let cust = custom();
        let mut rows: Vec<String> = CATALOG.iter().map(|e| format!("[{}] {:<26} {}", if on.iter().any(|i| i == e.id) { "x" } else { " " }, e.name, e.about)).collect();
        for n in &cust {
            rows.push(format!("[{}] {:<26} your own list ({n})", if on.iter().any(|i| i == &format!("file:{n}")) { "x" } else { " " }, n.trim_end_matches(".txt")));
        }
        let Some((i, b)) = list_w(ui, "Browser extensions", "Reviewed packs that only block sites or filter text. They never run code.", &rows, &["On / off", "Add my own list", "Close"], 1100) else { return };
        match b {
            0 => {
                let id = if i < CATALOG.len() { CATALOG[i].id.to_string() } else { format!("file:{}", cust[i - CATALOG.len()]) };
                let mut v = on.clone();
                if let Some(p) = v.iter().position(|x| *x == id) {
                    v.remove(p);
                } else {
                    v.push(id);
                }
                save(&v);
            }
            1 => {
                make_dir(DIR);
                let mut it = [info("Make a plain text file, one site per line (like ads.example.com),\nand put it in the folder  \\oskit\\data\\ext  on this drive (Files app, Whole drive).\nThen choose On / off for it here."), btn("OK")];
                form(ui, "Add my own list", &mut it, "");
            }
            _ => return,
        }
    }
}

// ---------------------------------------------------------------- assistant

const STOP: &[&str] = &["the", "a", "an", "and", "or", "but", "of", "to", "in", "on", "for", "with", "is", "are", "was", "were", "be", "been", "it", "its", "this", "that", "these", "those", "as", "at", "by", "from", "not", "you", "your", "we", "our", "they", "their", "he", "she", "his", "her", "will", "can", "have", "has", "had", "do", "does", "so", "if", "than", "then", "there", "which", "who", "what", "when", "how", "also", "more", "about", "into", "such", "no", "yes"];

fn words(s: &str) -> Vec<String> {
    s.split(|c: char| !c.is_alphanumeric()).map(|w| w.to_lowercase()).filter(|w| w.len() > 2 && !STOP.contains(&w.as_str())).collect()
}

fn sentences(lines: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    for l in lines {
        let l = l.trim();
        if l.chars().count() < 25 {
            continue;
        }
        let mut cur = String::new();
        for c in l.chars() {
            cur.push(c);
            if matches!(c, '.' | '!' | '?') && cur.chars().count() > 25 {
                out.push(core::mem::take(&mut cur).trim().to_string());
            }
        }
        if cur.trim().chars().count() > 25 {
            out.push(cur.trim().to_string());
        }
    }
    out
}

fn top(sents: &[String], score: impl Fn(&str) -> f32, n: usize) -> Vec<String> {
    let mut idx: Vec<(usize, f32)> = sents.iter().enumerate().map(|(i, s)| (i, score(s))).filter(|(_, v)| *v > 0.0).collect();
    idx.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(core::cmp::Ordering::Equal));
    idx.truncate(n);
    idx.sort_by_key(|x| x.0);
    idx.into_iter().map(|(i, _)| sents[i].clone()).collect()
}

fn settings() -> (String, usize) {
    let t = read_text("\\oskit\\data\\assistant.txt");
    let mut name = "Helper".to_string();
    let mut n = 4usize;
    for l in t.lines() {
        if let Some(v) = l.strip_prefix("name=") {
            name = v.trim().chars().take(20).collect();
        } else if let Some(v) = l.strip_prefix("sentences=") {
            n = v.trim().parse().unwrap_or(4).clamp(1, 10);
        }
    }
    (name, n)
}

pub fn assistant(ui: &mut Ui, title: &str, lines: &[String]) {
    loop {
        let (name, n) = settings();
        let rows = vec!["Summarise this page".to_string(), "Ask a question about this page".to_string(), "Settings for the assistant".to_string()];
        let Some((row, b)) = list(ui, &format!("{name}, the on-device assistant"), "Runs on this computer only. It picks the most relevant sentences of the page; it is not a chat model.", &rows, &["Open", "Close"]) else { return };
        if b != 0 {
            return;
        }
        let sents = sentences(lines);
        match row {
            0 => {
                if sents.len() < 3 {
                    notice(ui, &name, "There is not enough text on this page to summarise.");
                    continue;
                }
                let mut freq: Vec<(String, f32)> = Vec::new();
                for w in words(&lines.join(" ")) {
                    match freq.iter_mut().find(|f| f.0 == w) {
                        Some(f) => f.1 += 1.0,
                        None => freq.push((w, 1.0)),
                    }
                }
                let score = |s: &str| {
                    let w = words(s);
                    if w.is_empty() {
                        return 0.0;
                    }
                    let t: f32 = w.iter().map(|x| freq.iter().find(|f| &f.0 == x).map_or(0.0, |f| f.1)).sum();
                    t / (w.len() as f32).max(8.0)
                };
                let pick = top(&sents, score, n);
                let mut t = format!("{title}\n\n");
                for p in pick {
                    t += &format!("- {p}\n");
                }
                notice(ui, "Summary", &t);
            }
            1 => {
                let mut it = [text("Your question", ""), btn("Ask"), btn("Cancel")];
                if form(ui, "Ask about this page", &mut it, "") != Some(1) {
                    continue;
                }
                let q = words(&val(&it, 0));
                if q.is_empty() {
                    continue;
                }
                let pick = top(&sents, |s| { let w = words(s); q.iter().filter(|x| w.contains(x)).count() as f32 }, 3);
                if pick.is_empty() {
                    notice(ui, &name, "I could not find anything about that on this page.");
                } else {
                    notice(ui, "Best matches on this page", &pick.iter().map(|p| format!("- {p}")).collect::<Vec<_>>().join("\n"));
                }
            }
            _ => {
                let mut it = [text("Assistant name", &name), text("Sentences in a summary (1 to 10)", &format!("{n}")), btn("Save"), btn("Cancel")];
                if form(ui, "Assistant settings", &mut it, "") == Some(2) {
                    let nn: usize = val(&it, 1).trim().parse().unwrap_or(4).clamp(1, 10);
                    let nm: String = val(&it, 0).chars().filter(|c| c.is_alphanumeric() || *c == ' ').take(20).collect();
                    write("\\oskit\\data\\assistant.txt", format!("name={}\nsentences={nn}\n", if nm.is_empty() { "Helper".into() } else { nm }).as_bytes());
                }
            }
        }
    }
}
