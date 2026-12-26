//! The generated program: machine code, constant texts and type descriptions.
//!
//! `kolay run` loads it straight into memory, `kolay build` appends it to the runner.
//! Both take the same path, so they behave the same.
use crate::ffi;
use crate::runtime::{self, Case, Defaults, Desc, Kind};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::Path;

/// A place in the code whose address is known only after loading
#[derive(Debug)]
pub struct Reloc { pub at: u32, pub kind: Fix, pub to: Target, pub add: i64 }

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Fix { Abs8, Rel4, Arm26 }

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Target { Func(u32), Rt(u32), Desc(u32), Text(u32), C(u32) }

/// Describes the same thing as `runtime::Kind`, but holds indexes instead of addresses.
#[derive(Debug)]
pub struct DescInfo { pub slots: u32, pub heap: bool, pub kind: u8, pub name: String, pub parts: Vec<(String, u32)>, pub cases: Vec<(String, u32, Vec<(String, u32)>)>, pub has: Vec<bool>, pub defaults: Option<u32> }

/// A call in the code
#[derive(Debug)]
pub struct Call {
    /// The place it returns to
    pub at: u32,
    /// How far the frame of the function is above the stack at the call
    pub frame: u32,
    /// Does it leave the generated code?
    pub native: bool,
    /// Indexes into `Image::places`, the innermost last
    pub places: Vec<u32>,
}

#[derive(Default, Debug)]
pub struct Image {
    pub code: Vec<u8>,
    /// The places of the functions inside `code`
    pub funcs: Vec<u32>,
    pub relocs: Vec<Reloc>,
    pub texts: Vec<String>,
    pub descs: Vec<DescInfo>,
    /// The names of the runtime functions used
    pub rt: Vec<String>,
    /// The C functions used: library and name
    pub c: Vec<(String, String)>,
    pub files: Vec<String>,
    /// The names of the functions
    pub names: Vec<String>,
    /// (function, file and line)
    pub places: Vec<(u32, u64)>,
    pub calls: Vec<Call>,
    pub entry: u32,
    pub threads: bool,
}

/// The generated start code. Every function receives the lowest address the stack may reach.
pub type Entry = extern "C" fn(usize);

pub const LIST: u8 = 5;
pub const OPT: u8 = 6;
pub const RES: u8 = 7;
pub const MAP: u8 = 8;
pub const TUPLE: u8 = 9;
pub const FN: u8 = 10;
pub const STRUCT: u8 = 11;
pub const ENUM: u8 = 12;
pub const HANDLE: u8 = 13;
pub const PTR: u8 = 14;
pub const BYTE: u8 = 15;
pub const BOX: u8 = 16;
pub const DYN: u8 = 17;

impl Image {
    /// Places the program in memory. It stays there until the program ends.
    /// `dir`: the folder where C libraries are searched first
    pub fn load(self, dir: &Path) -> Result<Entry, String> {
        let known = runtime::symbols();
        let mut rt = vec![];
        for n in &self.rt { rt.push(known.iter().find(|k| k.0 == n).ok_or_else(|| format!("{n} is missing"))?.1 as u64); }
        let c = ffi::load(&self.c, dir)?;
        let texts: Vec<&'static str> = self.texts.into_iter().map(|t| &*Box::leak(t.into_boxed_str())).collect();
        let mem = region::alloc(self.code.len().max(1), region::Protection::READ_WRITE).map_err(|e| e.to_string())?;
        // The code is needed until the program ends.
        let base = std::mem::ManuallyDrop::new(mem).as_mut_ptr::<u8>();
        let func = |i: u32| base as u64 + self.funcs[i as usize] as u64;
        // The descriptions refer to each other, so space is reserved for all of them first.
        let descs: Vec<*mut Desc> = self.descs.iter().map(|_| Box::into_raw(Box::new(Desc { slots: 0, heap: false, kind: Kind::Void }))).collect();
        let desc = |i: u32| descs[i as usize] as *const Desc;
        for (d, to) in self.descs.into_iter().zip(&descs) {
            let named = |ps: Vec<(String, u32)>| -> Vec<(String, *const Desc)> { ps.into_iter().map(|(n, t)| (n, desc(t))).collect() };
            let part = |i: usize| desc(d.parts[i].1);
            let kind = match d.kind {
                0 => Kind::Int,
                1 => Kind::Float,
                2 => Kind::Bool,
                3 => Kind::Str,
                LIST => Kind::List(part(0)),
                OPT => Kind::Opt(part(0)),
                RES => Kind::Res(part(0), part(1)),
                MAP => Kind::Map(part(0), part(1), part(2)),
                TUPLE => Kind::Tuple(d.parts.iter().map(|p| desc(p.1)).collect()),
                FN => Kind::Fn,
                STRUCT => Kind::Struct(d.name, named(d.parts), Defaults { has: d.has, code: d.defaults.map_or(std::ptr::null(), |f| func(f) as *const u8) }),
                ENUM => Kind::Enum(d.name, d.cases.into_iter().map(|(name, offset, fs)| Case { name, offset: offset as usize, fields: named(fs) }).collect()),
                HANDLE => Kind::Handle(d.name),
                PTR => Kind::Ptr,
                BYTE => Kind::Byte,
                BOX => Kind::Box(part(0)),
                DYN => Kind::Dyn(d.parts.iter().map(|p| desc(p.1)).collect()),
                _ => Kind::Void,
            };
            unsafe { **to = Desc { slots: d.slots as usize, heap: d.heap, kind }; }
        }
        let mut code = self.code;
        for r in &self.relocs {
            let to = match r.to {
                Target::Func(i) => func(i),
                Target::Rt(i) => rt[i as usize],
                Target::Desc(i) => desc(i) as u64,
                Target::Text(i) => texts[i as usize].as_ptr() as u64,
                Target::C(i) => c[i as usize],
            };
            let (to, at) = (to.wrapping_add(r.add as u64), r.at as usize);
            match r.kind {
                Fix::Abs8 => code[at..at + 8].copy_from_slice(&to.to_le_bytes()),
                Fix::Rel4 => {
                    let d = to.wrapping_sub(base as u64 + at as u64) as i64;
                    let d = i32::try_from(d).map_err(|_| "the code is too large".to_string())?;
                    code[at..at + 4].copy_from_slice(&d.to_le_bytes());
                }
                // A call on ARM counts in instructions of 4 bytes, and has 26 bits for it.
                Fix::Arm26 => {
                    let d = to.wrapping_sub(base as u64 + at as u64) as i64 >> 2;
                    if d.abs() >= 1 << 25 { return Err("the code is too large".into()); }
                    let op = u32::from_le_bytes(code[at..at + 4].try_into().unwrap());
                    code[at..at + 4].copy_from_slice(&(op & !0x03ff_ffff | d as u32 & 0x03ff_ffff).to_le_bytes());
                }
            }
        }
        unsafe {
            std::ptr::copy_nonoverlapping(code.as_ptr(), base, code.len());
            // Memory is either writable or executable, never both.
            region::protect(base, code.len().max(1), region::Protection::READ_EXECUTE).map_err(|e| e.to_string())?;
            #[cfg(target_arch = "aarch64")]
            forget_old_code(base, code.len());
        }
        let _ = runtime::FILES.set(self.files);
        let _ = crate::trace::CODE.set(crate::trace::Code { base: base as usize, size: code.len(), names: self.names, places: self.places, calls: self.calls });
        runtime::set_threads(self.threads);
        Ok(unsafe { std::mem::transmute::<*const u8, Entry>(func(self.entry) as *const u8) })
    }

    // ------------------------------------------------------------ single file

    fn bytes(&self) -> Vec<u8> {
        let mut w = Out(vec![]);
        w.blob(&self.code);
        w.list(&self.funcs, |w, f| w.num(*f as u64));
        w.list(&self.relocs, |w, r| {
            w.num(r.at as u64);
            let (t, i) = match r.to { Target::Func(i) => (0, i), Target::Rt(i) => (1, i), Target::Desc(i) => (2, i), Target::Text(i) => (3, i), Target::C(i) => (4, i) };
            w.num(t << 2 | r.kind as u64);
            w.num(i as u64);
            w.num(r.add as u64);
        });
        w.list(&self.texts, |w, t| w.blob(t.as_bytes()));
        let parts = |w: &mut Out, ps: &Vec<(String, u32)>| w.list(ps, |w, (n, t)| { w.blob(n.as_bytes()); w.num(*t as u64); });
        w.list(&self.descs, |w, d| {
            w.num(d.slots as u64);
            w.num(d.heap as u64);
            w.num(d.kind as u64);
            w.blob(d.name.as_bytes());
            parts(w, &d.parts);
            w.list(&d.cases, |w, (n, o, ps)| { w.blob(n.as_bytes()); w.num(*o as u64); parts(w, ps); });
            w.list(&d.has, |w, h| w.num(*h as u64));
            w.num(d.defaults.map_or(0, |f| f as u64 + 1));
        });
        w.list(&self.rt, |w, t| w.blob(t.as_bytes()));
        w.list(&self.c, |w, (l, n)| { w.blob(l.as_bytes()); w.blob(n.as_bytes()); });
        w.list(&self.files, |w, t| w.blob(t.as_bytes()));
        w.list(&self.names, |w, t| w.blob(t.as_bytes()));
        w.list(&self.places, |w, (f, l)| { w.num(*f as u64); w.num(*l); });
        w.list(&self.calls, |w, c| { w.num(c.at as u64); w.num((c.frame as u64) << 1 | c.native as u64); w.list(&c.places, |w, p| w.num(*p as u64)); });
        w.num(self.entry as u64);
        w.num(self.threads as u64);
        w.0
    }

    fn from_bytes(b: &[u8]) -> Option<Image> {
        let mut r = In(b);
        let parts = |r: &mut In| r.list(|r| Some((r.text()?, r.num()? as u32)));
        Some(Image {
            code: r.blob()?.to_vec(),
            funcs: r.list(|r| Some(r.num()? as u32))?,
            relocs: r.list(|r| {
                let at = r.num()? as u32;
                let t = r.num()?;
                let i = r.num()? as u32;
                let to = match t >> 2 { 0 => Target::Func(i), 1 => Target::Rt(i), 2 => Target::Desc(i), 3 => Target::Text(i), _ => Target::C(i) };
                Some(Reloc { at, kind: match t & 3 { 0 => Fix::Abs8, 1 => Fix::Rel4, _ => Fix::Arm26 }, to, add: r.num()? as i64 })
            })?,
            texts: r.list(|r| r.text())?,
            descs: r.list(|r| Some(DescInfo {
                slots: r.num()? as u32, heap: r.num()? != 0, kind: r.num()? as u8, name: r.text()?, parts: parts(r)?,
                cases: r.list(|r| Some((r.text()?, r.num()? as u32, parts(r)?)))?,
                has: r.list(|r| Some(r.num()? != 0))?,
                defaults: match r.num()? { 0 => None, n => Some(n as u32 - 1) },
            }))?,
            rt: r.list(|r| r.text())?,
            c: r.list(|r| Some((r.text()?, r.text()?)))?,
            files: r.list(|r| r.text())?,
            names: r.list(|r| r.text())?,
            places: r.list(|r| Some((r.num()? as u32, r.num()?)))?,
            calls: r.list(|r| {
                let at = r.num()? as u32;
                let f = r.num()?;
                Some(Call { at, frame: (f >> 1) as u32, native: f & 1 == 1, places: r.list(|r| Some(r.num()? as u32))? })
            })?,
            entry: r.num()? as u32,
            threads: r.num()? != 0,
        })
    }

    /// Writes a file that works on its own: the runner itself, followed by the program.
    pub fn write_exe(&self, path: &Path) -> Result<(), String> {
        let me = std::env::current_exe().map_err(|e| e.to_string())?;
        let mut exe = std::fs::read(&me).map_err(|e| format!("cannot read {}: {e}", me.display()))?;
        let data = self.bytes();
        let sum = checksum(&data);
        exe.extend_from_slice(&data);
        exe.extend_from_slice(&(data.len() as u64).to_le_bytes());
        exe.extend_from_slice(&sum.to_le_bytes());
        exe.extend_from_slice(MAGIC);
        let fail = |e: std::io::Error| format!("cannot write {}: {e}", path.display());
        let mut o = std::fs::OpenOptions::new();
        o.write(true).create(true).truncate(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o755);
        o.open(path).map_err(fail)?.write_all(&exe).map_err(fail)
    }

    /// The program appended to this runner, if there is one
    pub fn attached() -> Option<Result<Image, String>> {
        let mut f = std::fs::File::open(std::env::current_exe().ok()?).ok()?;
        let size = f.metadata().ok()?.len();
        let tail = 16 + MAGIC.len() as u64;
        f.seek(SeekFrom::Start(size.checked_sub(tail)?)).ok()?;
        let mut end = vec![];
        f.read_to_end(&mut end).ok()?;
        if &end[16..] != MAGIC { return None; }
        let broken = || Err("the program file is damaged, build it again".to_string());
        let len = u64::from_le_bytes(end[..8].try_into().unwrap());
        let Some(start) = (size - tail).checked_sub(len) else { return Some(broken()) };
        let mut data = vec![0; len as usize];
        if f.seek(SeekFrom::Start(start)).is_err() || f.read_exact(&mut data).is_err() || checksum(&data).to_le_bytes() != end[8..16] { return Some(broken()); }
        Some(match Image::from_bytes(&data) { Some(i) => Ok(i), None => broken() })
    }
}

/// ARM processors keep read instructions, and do not notice that the memory has changed.
#[cfg(target_arch = "aarch64")]
unsafe fn forget_old_code(at: *mut u8, size: usize) {
    #[cfg(target_os = "macos")]
    unsafe {
        unsafe extern "C" { fn sys_icache_invalidate(at: *mut u8, size: usize); }
        sys_icache_invalidate(at, size)
    }
    #[cfg(target_os = "linux")]
    unsafe {
        unsafe extern "C" { fn __clear_cache(from: *mut u8, to: *mut u8); }
        __clear_cache(at, at.add(size))
    }
}

const MAGIC: &[u8] = b"kolay-program-0.8";

/// Catches damage such as an unfinished download (FNV-1a).
fn checksum(b: &[u8]) -> u64 { b.iter().fold(0xcbf29ce484222325, |h, x| (h ^ *x as u64).wrapping_mul(0x100000001b3)) }

struct Out(Vec<u8>);
impl Out {
    fn num(&mut self, mut n: u64) {
        while n >= 0x80 { self.0.push(n as u8 | 0x80); n >>= 7; }
        self.0.push(n as u8);
    }
    fn blob(&mut self, b: &[u8]) { self.num(b.len() as u64); self.0.extend_from_slice(b); }
    fn list<T>(&mut self, v: &[T], f: impl Fn(&mut Out, &T)) { self.num(v.len() as u64); for x in v { f(self, x); } }
}

struct In<'a>(&'a [u8]);
impl<'a> In<'a> {
    fn num(&mut self) -> Option<u64> {
        let (mut n, mut s) = (0u64, 0);
        loop {
            let (b, rest) = self.0.split_first()?;
            self.0 = rest;
            n |= ((b & 0x7f) as u64).checked_shl(s)?;
            if b & 0x80 == 0 { return Some(n); }
            s += 7;
        }
    }
    fn blob(&mut self) -> Option<&'a [u8]> {
        let n = self.num()? as usize;
        let (a, b) = self.0.split_at_checked(n)?;
        self.0 = b;
        Some(a)
    }
    fn text(&mut self) -> Option<String> { String::from_utf8(self.blob()?.to_vec()).ok() }
    fn list<T>(&mut self, mut f: impl FnMut(&mut In<'a>) -> Option<T>) -> Option<Vec<T>> {
        let n = self.num()?;
        let mut out = vec![];
        for _ in 0..n { out.push(f(self)?); }
        Some(out)
    }
}
