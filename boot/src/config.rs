//! The `\oskit\config.txt` file written by the builder: one `key=value` per line.
//! Values are leaked so they stay valid after boot services are gone.
use alloc::{boxed::Box, string::String, vec::Vec};

pub struct Config(Vec<(&'static str, &'static str)>);

impl Config {
    pub fn parse(bytes: &[u8]) -> Config {
        let text: &'static str = Box::leak(String::from_utf8_lossy(bytes).into_owned().into_boxed_str());
        Config(text.lines().filter_map(|l| l.split_once('=')).collect())
    }
    pub fn get(&self, key: &str) -> Option<&'static str> {
        self.0.iter().find(|(k, _)| *k == key).map(|(_, v)| *v)
    }
    pub fn str(&self, key: &str, default: &'static str) -> &'static str {
        self.get(key).unwrap_or(default)
    }
    pub fn color(&self, key: &str, default: u32) -> u32 {
        self.get(key).and_then(|v| u32::from_str_radix(v, 16).ok()).unwrap_or(default)
    }
    pub fn num(&self, key: &str, default: u64) -> u64 {
        self.get(key).and_then(|v| v.parse().ok()).unwrap_or(default)
    }
}
