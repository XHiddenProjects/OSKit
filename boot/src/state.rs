//! Fixed-size memory used by the command line: variables, aliases, files and
//! history. Nothing here allocates, so it works with and without the firmware.
use crate::config::Config;

pub const NAME: usize = 16;
pub const VAL: usize = 64;
pub const FILE_MAX: usize = 2048;
pub const FILES: usize = 16;
pub const LINE: usize = 128;
const HISTORY: usize = 8;

fn text(b: &[u8]) -> &str {
    core::str::from_utf8(b).unwrap_or("")
}

#[derive(Clone, Copy)]
pub struct Slot {
    name: [u8; NAME],
    nlen: u8,
    val: [u8; VAL],
    vlen: u8,
}

impl Slot {
    const EMPTY: Slot = Slot { name: [0; NAME], nlen: 0, val: [0; VAL], vlen: 0 };
    pub fn name(&self) -> &str {
        text(&self.name[..self.nlen as usize])
    }
    pub fn value(&self) -> &str {
        text(&self.val[..self.vlen as usize])
    }
}

/// A small table of `name = text` pairs.
pub struct Table<const N: usize> {
    slots: [Slot; N],
}

impl<const N: usize> Table<N> {
    pub const fn new() -> Self {
        Table { slots: [Slot::EMPTY; N] }
    }
    pub fn get(&self, name: &str) -> Option<&str> {
        self.slots.iter().find(|s| s.nlen > 0 && s.name() == name).map(|s| s.value())
    }
    /// False when the name is invalid or the table is full.
    pub fn set(&mut self, name: &str, value: &str) -> bool {
        let ok = !name.is_empty() && name.len() <= NAME && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_');
        if !ok {
            return false;
        }
        let i = self.slots.iter().position(|s| s.nlen > 0 && s.name() == name).or_else(|| self.slots.iter().position(|s| s.nlen == 0));
        let Some(i) = i else { return false };
        let s = &mut self.slots[i];
        s.name[..name.len()].copy_from_slice(name.as_bytes());
        s.nlen = name.len() as u8;
        let n = value.len().min(VAL);
        s.val[..n].copy_from_slice(&value.as_bytes()[..n]);
        s.vlen = n as u8;
        true
    }
    pub fn remove(&mut self, name: &str) -> bool {
        match self.slots.iter_mut().find(|s| s.nlen > 0 && s.name() == name) {
            Some(s) => {
                s.nlen = 0;
                true
            }
            None => false,
        }
    }
    pub fn iter(&self) -> impl Iterator<Item = &Slot> {
        self.slots.iter().filter(|s| s.nlen > 0)
    }
}

#[derive(Clone, Copy)]
pub struct File {
    name: [u8; NAME],
    nlen: u8,
    data: [u8; FILE_MAX],
    len: u16,
}

impl File {
    const EMPTY: File = File { name: [0; NAME], nlen: 0, data: [0; FILE_MAX], len: 0 };
    pub fn name(&self) -> &str {
        text(&self.name[..self.nlen as usize])
    }
    pub fn data(&self) -> &[u8] {
        &self.data[..self.len as usize]
    }
}

pub struct History {
    lines: [[u8; LINE]; HISTORY],
    lens: [u8; HISTORY],
    /// Total number of lines ever added.
    count: usize,
}

impl History {
    pub fn push(&mut self, line: &str) {
        let line = line.trim();
        if line.is_empty() || self.get(1) == Some(line) {
            return;
        }
        let i = self.count % HISTORY;
        let n = line.len().min(LINE);
        self.lines[i][..n].copy_from_slice(&line.as_bytes()[..n]);
        self.lens[i] = n as u8;
        self.count += 1;
    }
    /// `back` = 1 is the most recent line.
    pub fn get(&self, back: usize) -> Option<&str> {
        if back == 0 || back > self.count.min(HISTORY) {
            return None;
        }
        let i = (self.count - back) % HISTORY;
        Some(text(&self.lines[i][..self.lens[i] as usize]))
    }
    pub fn len(&self) -> usize {
        self.count.min(HISTORY)
    }
}

pub struct State {
    pub vars: Table<16>,
    pub aliases: Table<8>,
    files: [File; FILES],
    pub history: History,
    pub depth: u8,
    loaded: bool,
}

static mut STATE: State = State {
    vars: Table::new(),
    aliases: Table::new(),
    files: [File::EMPTY; FILES],
    history: History { lines: [[0; LINE]; HISTORY], lens: [0; HISTORY], count: 0 },
    depth: 0,
    loaded: false,
};

/// The one shared state. The kernel runs on a single processor without interrupts.
pub fn get() -> &'static mut State {
    // SAFETY: single-threaded; callers never hold two of these across a call that takes another.
    unsafe { &mut *(&raw mut STATE) }
}

impl State {
    pub fn load(&mut self, cfg: &Config) {
        if self.loaded {
            return;
        }
        self.loaded = true;
        for (name, body) in cfg.files() {
            // "\n" in the setting is a line break (no allocation: the kernel may have no heap).
            let mut data = [0u8; FILE_MAX];
            let (b, mut n, mut i) = (body.as_bytes(), 0, 0);
            while i < b.len() && n < FILE_MAX {
                if b[i] == b'\\' && b.get(i + 1) == Some(&b'n') {
                    data[n] = b'\n';
                    i += 2;
                } else {
                    data[n] = b[i];
                    i += 1;
                }
                n += 1;
            }
            let _ = self.write(name, &data[..n], false);
        }
    }
    pub fn file(&self, name: &str) -> Option<&File> {
        self.files.iter().find(|f| f.nlen > 0 && f.name() == name)
    }
    pub fn files(&self) -> impl Iterator<Item = &File> {
        self.files.iter().filter(|f| f.nlen > 0)
    }
    /// Creates or changes a file. Text beyond the size limit is cut off.
    pub fn write(&mut self, name: &str, data: &[u8], append: bool) -> bool {
        let ok = !name.is_empty() && name.len() <= NAME && name.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'));
        if !ok {
            return false;
        }
        let i = self.files.iter().position(|f| f.nlen > 0 && f.name() == name).or_else(|| self.files.iter().position(|f| f.nlen == 0));
        let Some(i) = i else { return false };
        let f = &mut self.files[i];
        if f.nlen == 0 {
            f.name[..name.len()].copy_from_slice(name.as_bytes());
            f.nlen = name.len() as u8;
            f.len = 0;
        }
        if !append {
            f.len = 0;
        }
        let at = f.len as usize;
        let n = data.len().min(FILE_MAX - at);
        f.data[at..at + n].copy_from_slice(&data[..n]);
        f.len = (at + n) as u16;
        true
    }
    pub fn remove(&mut self, name: &str) -> bool {
        match self.files.iter_mut().find(|f| f.nlen > 0 && f.name() == name) {
            Some(f) => {
                f.nlen = 0;
                true
            }
            None => false,
        }
    }
}
