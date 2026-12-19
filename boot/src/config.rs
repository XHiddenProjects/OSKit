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
    /// Commands invented in the builder: lines `cmd.NAME=text`.
    pub fn custom(&self, name: &str) -> Option<&'static str> {
        self.0.iter().find_map(|(k, v)| (k.strip_prefix("cmd")?.strip_prefix('.')? == name).then_some(*v))
    }
    /// Commands written in OSKit Script: lines `script.NAME=<hex bytecode>`.
    pub fn script(&self, name: &str) -> Option<&'static str> {
        self.0.iter().find_map(|(k, v)| (k.strip_prefix("script")?.strip_prefix('.')? == name).then_some(*v))
    }
    /// Files that exist when the kernel starts: lines `file.NAME=text`.
    pub fn files(&self) -> impl Iterator<Item = (&'static str, &'static str)> + '_ {
        self.0.iter().filter_map(|(k, v)| Some((k.strip_prefix("file")?.strip_prefix('.')?, *v)))
    }
    pub fn customs(&self) -> impl Iterator<Item = &'static str> + '_ {
        self.0.iter().filter_map(|(k, _)| k.strip_prefix("cmd").or_else(|| k.strip_prefix("script"))?.strip_prefix('.'))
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
