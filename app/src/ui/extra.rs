//! Pages for the built-in privacy relay and Secure Boot signing.
use super::*;
use oskit_core::{relay, secureboot};

pub struct Extra {
    pub relay: Option<relay::Relay>,
    port: String,
    token: String,
    mode: usize,
    country: usize,
    proxies: String,
    hops: String,
    backups: String,
    msg: Option<(bool, String)>,
    sb_owner: String,
    sb_on: bool,
    sb_msg: Option<(bool, String)>,
}

impl Default for Extra {
    fn default() -> Self {
        let sb_on = secureboot::has_keys(&sb_dir()) && std::fs::metadata(sb_dir().join("enabled")).is_ok();
        if sb_on {
            secureboot::set_signing(Some(sb_dir()));
        }
        Extra { relay: None, port: "8088".into(), token: relay::random_token(), mode: 0, country: 13, proxies: String::new(), hops: String::new(), backups: String::new(), msg: None, sb_owner: String::new(), sb_on, sb_msg: None }
    }
}

fn sb_dir() -> PathBuf {
    data_dir().join("secureboot")
}

impl App {
    pub(super) fn page_privacy(&mut self, ui: &mut egui::Ui) {
        heading(ui, "Privacy relay", "Runs on this computer. Your OS's browser asks it for pages, so sites see the relay's address, not yours.");
        let x = &mut self.x;
        if let Some((s, vm_addr)) = x.relay.as_ref().map(|r| (r.status.lock().unwrap().clone(), r.address_for_vm())) {
            card(ui, "Relay is on", "", |ui| {
                ui.horizontal(|ui| {
                    theme::chip(ui, if s.ready { "READY" } else { "STARTING" }, if s.ready { OK } else { WARNING });
                    ui.label(&s.text);
                });
                muted(ui, &format!("Pages fetched so far: {}", s.requests));
                ui.add_space(6.0);
                ui.label(RichText::new("In your OS's browser: Menu > Settings and privacy").strong());
                ui.label(format!("Privacy relay address:  {}", vm_addr));
                ui.label(format!("Relay token:  {}", x.token));
                ui.label("Hide my IP:  On");
                muted(ui, "That address works from a virtual machine started by OSKit. A real computer cannot reach this relay (it only listens on this computer, on purpose).");
                ui.add_space(6.0);
                if ui.add(theme::danger("Stop the relay")).clicked() {
                    if let Some(r) = x.relay.take() {
                        r.stop();
                    }
                }
            });
            ui.ctx().request_repaint_after(Duration::from_millis(500));
        } else {
            card(ui, "Where should it leave from?", "", |ui| {
                ui.radio_value(&mut x.mode, 0, "This computer (hides the OS, not your address)");
                ui.radio_value(&mut x.mode, 1, "The Tor network: three hops, leaving from a country you pick");
                ui.radio_value(&mut x.mode, 2, "My own proxy servers, one per country");
                if x.mode == 1 {
                    ui.horizontal(|ui| {
                        ui.label("Exit country:");
                        let name = |i: usize| if i == 0 { "Any country".to_string() } else { relay::COUNTRIES[i - 1].1.to_string() };
                        egui::ComboBox::from_id_salt("cc").selected_text(name(x.country)).height(300.0).show_ui(ui, |ui| {
                            for i in 0..=relay::COUNTRIES.len() {
                                ui.selectable_value(&mut x.country, i, name(i));
                            }
                        });
                    });
                    if relay::tor_installed() {
                        muted(ui, "Tor is installed.");
                    } else {
                        theme::notice(ui, WARNING, "The free Tor program is not installed. Install \"tor\" (Windows: Tor Expert Bundle, Mac: brew install tor, Linux: your package manager), then press Start.");
                    }
                }
                if x.mode == 2 {
                    muted(ui, "One per line, like:  de=socks5://host:1080   or   us=http://host:3128");
                    ui.add(egui::TextEdit::multiline(&mut x.proxies).desired_rows(4).desired_width(f32::INFINITY).code_editor());
                }
            });
            card(ui, "More hops (optional)", "Pass pages through other OSKit relays first, one per line, as  http://host:port|token. Each one only knows the hop before and after it.", |ui| {
                ui.add(egui::TextEdit::multiline(&mut x.hops).desired_rows(2).desired_width(f32::INFINITY).code_editor());
            });
            card(ui, "Backup relays (optional)", "Tried in turn if the first relay above does not answer. Same format. OSKit never falls back to a direct connection, because that would show your real address. For several proxies in one country, add several lines: they back each other up.", |ui| {
                ui.add(egui::TextEdit::multiline(&mut x.backups).desired_rows(2).desired_width(f32::INFINITY).code_editor());
            });
            card(ui, "Connection", "", |ui| {
                ui.horizontal(|ui| {
                    ui.label("Port:");
                    ui.add(egui::TextEdit::singleline(&mut x.port).desired_width(70.0));
                    ui.label("Token:");
                    ui.add(egui::TextEdit::singleline(&mut x.token).desired_width(200.0));
                });
            });
            if let Some((ok, m)) = &x.msg {
                theme::notice(ui, if *ok { OK } else { DANGER }, m);
            }
            if ui.add(theme::primary("Start the relay")).clicked() {
                let mode = match x.mode {
                    1 => Ok(relay::Mode::Tor(if x.country == 0 { String::new() } else { relay::COUNTRIES[x.country - 1].0.to_string() })),
                    2 => {
                        let l: Vec<(String, String)> = x.proxies.lines().filter_map(|l| l.split_once('=')).map(|(a, b)| (a.trim().to_ascii_lowercase(), b.trim().to_string())).filter(|(a, b)| a.len() == 2 && b.contains("://")).collect();
                        if l.is_empty() { Err("Add at least one proxy line, like  de=socks5://host:1080".to_string()) } else { Ok(relay::Mode::Proxies(l)) }
                    }
                    _ => Ok(relay::Mode::Direct),
                };
                let port = x.port.trim().parse::<u16>().map_err(|_| "The port must be a number.".to_string());
                match (mode, port) {
                    (Ok(mode), Ok(port)) => {
                        let hops = x.hops.lines().map(str::trim).filter(|l| l.starts_with("http")).map(str::to_string).collect();
                        let backups = x.backups.lines().map(str::trim).filter(|l| l.starts_with("http")).map(str::to_string).collect();
                        let cfg = relay::Config { port, token: x.token.trim().to_string(), mode, hops, backups, allow_private: false };
                        match relay::Relay::start(cfg, &data_dir().join("relay")) {
                            Ok(r) => {
                                x.relay = Some(r);
                                x.msg = None;
                            }
                            Err(e) => x.msg = Some((false, format!("{e:#}"))),
                        }
                    }
                    (Err(e), _) | (_, Err(e)) => x.msg = Some((false, e)),
                }
            }
        }
        card(ui, "What this does and does not do", "", |ui| {
            muted(ui, "Hides your address from websites. It does not hide pages from whoever runs the exit (Tor exit, your proxy or the last relay), so use HTTPS sites. It is not a VPN: only the browser's page requests go through it. Choosing a country needs Tor or a proxy you have in that country: OSKit does not run servers of its own.");
        });
    }

    pub(super) fn page_secureboot(&mut self, ui: &mut egui::Ui) {
        heading(ui, "Secure Boot", "Sign your OS so computers with Secure Boot on will start it.");
        let x = &mut self.x;
        let dir = sb_dir();
        let tool = secureboot::signer_available();
        card(ui, "Your signing key", "A private key made on this computer. It never goes onto a disk. Keep a backup.", |ui| {
            if secureboot::has_keys(&dir) {
                theme::chip(ui, "KEY READY", OK);
            } else {
                ui.horizontal(|ui| {
                    ui.label("Your name or company:");
                    ui.add(egui::TextEdit::singleline(&mut x.sb_owner).desired_width(220.0));
                });
                if ui.add(theme::primary("Make my key")).clicked() {
                    x.sb_msg = Some(match secureboot::make_keys(&dir, &x.sb_owner) { Ok(()) => (true, "Key made.".into()), Err(e) => (false, format!("{e:#}")) });
                }
            }
        });
        card(ui, "Sign every build", "", |ui| {
            if tool.is_none() {
                theme::notice(ui, WARNING, "A signing program is needed: install \"sbsigntool\" (Linux) or \"osslsigncode\" (Windows, Mac, Linux) with your package manager.");
            }
            let can = secureboot::has_keys(&dir) && tool.is_some();
            if ui.add_enabled(can, egui::Checkbox::new(&mut x.sb_on, "Sign the boot program of new builds")).changed() {
                secureboot::set_signing(if x.sb_on { Some(dir.clone()) } else { None });
                let f = dir.join("enabled");
                if x.sb_on { let _ = std::fs::write(&f, "1"); } else { let _ = std::fs::remove_file(&f); }
            }
            muted(ui, "Rebuild after turning this on. The public certificate is copied to oskit\\keys\\oskit-secure-boot.cer on the disk.");
        });
        card(ui, "Make a computer trust it (one time per computer)", "", |ui| {
            muted(ui, "1. Open the computer's firmware setup (often Del, F2 or F10 at power on).\n2. Find Secure Boot > Key management (or Enroll DB key / Authorized signatures).\n3. Enroll the certificate file oskit-secure-boot.cer (from the OS disk, folder oskit\\keys).\n4. Save and restart. Some computers must be put in \"Setup mode\" first.");
            ui.add_space(4.0);
            if ui.add_enabled(secureboot::has_keys(&dir), egui::Button::new("Save the certificate file...")).clicked() {
                if let Some(p) = rfd::FileDialog::new().set_file_name("oskit-secure-boot.cer").save_file() {
                    x.sb_msg = Some(match secureboot::certificate(&dir).and_then(|c| Ok(std::fs::write(p, c)?)) { Ok(()) => (true, "Saved.".into()), Err(e) => (false, format!("{e:#}")) });
                }
            }
            muted(ui, "Only the boot program is signed. Linux kernels you add are not, so Linux inside a Secure Boot computer needs its own signing. Not tested on real hardware.");
        });
        if let Some((ok, m)) = &x.sb_msg {
            theme::notice(ui, if *ok { OK } else { DANGER }, m);
        }
    }
}
