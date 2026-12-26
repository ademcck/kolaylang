//! The bridge between the libraries written in the language (`src/std`) and the Rust code under them.
//!
//! A function in a `native!` block can be called from `src/std` as `__name(...)`. Its types are read
//! from the Rust signature, so a new function needs no change in the compiler.
//! The generated code writes all arguments one after another to memory and gives their address.
//! A one-slot result is wrapped as `T?`, so that every result comes back through memory.
use crate::mir::{Hk, Ty};
use crate::runtime::{self, Desc, Kind, List, Map, Str, at, grow, rt_list_new};
use crate::tasks::Handle;

pub struct Native { pub name: &'static str, pub code: *const u8, pub params: Vec<Ty>, pub ret: Ty }

/// Reads the arguments in order.
pub struct Args(pub *const u64);
impl Args {
    unsafe fn next(&mut self, slots: usize) -> *const u64 { let p = self.0; self.0 = unsafe { p.add(slots) }; p }
}

pub trait Get: Sized {
    fn ty() -> Ty;
    unsafe fn get(a: &mut Args) -> Self;
    /// Passes over an empty value, which is all zeros.
    unsafe fn skip(a: &mut Args) { unsafe { Self::get(a); } }
}
pub trait Put: Sized {
    fn ty() -> Ty;
    fn slots() -> usize { 1 }
    /// `out` is zeroed before.
    unsafe fn put(self, out: *mut u64);
    unsafe fn list(v: Vec<Self>) -> *mut List { unsafe {
        let (l, d) = (rt_list_new(0), Desc { slots: Self::slots(), heap: false, kind: Kind::Void });
        grow(l, &d, v.len() as i64);
        std::ptr::write_bytes((*l).data, 0, v.len() * d.slots);
        (*l).len = v.len() as i64;
        for (i, x) in v.into_iter().enumerate() { x.put(at(l, i as i64, &d)); }
        l
    } }
}

pub unsafe fn reply<T: Put>(v: T, out: *mut u64) { unsafe {
    let n = T::slots();
    if n == 0 { return; }
    let first = (n == 1) as usize;
    std::ptr::write_bytes(out, 0, first + n);
    if first == 1 { *out = 1; }
    v.put(out.add(first));
} }

/// A panic in a library cannot pass through the generated code.
pub fn guard(name: &str, f: impl FnOnce()) {
    if let Err(e) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)) {
        let text = e.downcast_ref::<String>().map(|s| s.as_str()).or(e.downcast_ref::<&str>().copied()).unwrap_or("");
        runtime::die(&format!("program stopped: internal error in {name}: {text}"), 0)
    }
}

macro_rules! native {
    ($table:ident: $(fn $n:ident($($p:ident: $t:ty),* $(,)?) $(-> $r:ty)? $b:block)*) => {
        $(pub extern "C" fn $n(args: *const u64, out: *mut u64) {
            crate::native::guard(stringify!($n), || {
                #[allow(unused_mut, unused_variables)] let mut args = crate::native::Args(args);
                $(let $p = unsafe { <$t as crate::native::Get>::get(&mut args) };)*
                #[allow(clippy::redundant_closure_call)] let r = (move || $(-> $r)? { $b })();
                unsafe { crate::native::reply(r, out) }
            })
        })*
        pub fn $table() -> Vec<crate::native::Native> {
            vec![$(crate::native::Native {
                name: stringify!($n), code: $n as *const u8,
                params: vec![$(<$t as crate::native::Get>::ty()),*],
                ret: crate::native::native!(@ret $($r)?),
            }),*]
        }
    };
    (@ret) => { crate::mir::Ty::Void };
    (@ret $r:ty) => { <$r as crate::native::Put>::ty() };
}
pub(crate) use native;

/// All functions the libraries can call
pub fn all() -> &'static [Native] {
    struct Table(Vec<Native>);
    // The addresses are of functions, they never change.
    unsafe impl Send for Table {}
    unsafe impl Sync for Table {}
    static ALL: std::sync::OnceLock<Table> = std::sync::OnceLock::new();
    &ALL.get_or_init(|| Table(crate::libs::natives())).0
}
pub fn symbols() -> Vec<(&'static str, *const u8)> { all().iter().map(|n| (n.name, n.code)).collect() }

// ---------------------------------------------------------------- arguments

impl Get for i64 { fn ty() -> Ty { Ty::Int } unsafe fn get(a: &mut Args) -> Self { unsafe { *a.next(1) as i64 } } }
impl Get for f64 { fn ty() -> Ty { Ty::Float } unsafe fn get(a: &mut Args) -> Self { unsafe { f64::from_bits(*a.next(1)) } } }
impl Get for bool { fn ty() -> Ty { Ty::Bool } unsafe fn get(a: &mut Args) -> Self { unsafe { *(a.next(1) as *const u8) != 0 } } }
impl<'a> Get for &'a str { fn ty() -> Ty { Ty::Str } unsafe fn get(a: &mut Args) -> &'a str { unsafe { (*(a.next(3) as *const Str)).get() } } }
unsafe fn items<'a, T>(l: *const List) -> &'a [T] { unsafe { if l.is_null() || (*l).len == 0 { &[] } else { std::slice::from_raw_parts((*l).data as *const T, (*l).len as usize) } } }
impl<'a> Get for &'a [u8] { fn ty() -> Ty { Ty::List(Box::new(Ty::Byte)) } unsafe fn get(a: &mut Args) -> Self { unsafe { items(*a.next(1) as *const List) } } }
impl<'a> Get for &'a [f64] { fn ty() -> Ty { Ty::List(Box::new(Ty::Float)) } unsafe fn get(a: &mut Args) -> Self { unsafe { items(*a.next(1) as *const List) } } }
impl<'a> Get for &'a [i64] { fn ty() -> Ty { Ty::List(Box::new(Ty::Int)) } unsafe fn get(a: &mut Args) -> Self { unsafe { items(*a.next(1) as *const List) } } }
impl<T: Get> Get for Vec<T> {
    fn ty() -> Ty { Ty::List(Box::new(T::ty())) }
    unsafe fn get(a: &mut Args) -> Self { unsafe {
        let l = *a.next(1) as *const List;
        if l.is_null() { return vec![]; }
        let mut at = Args((*l).data);
        (0..(*l).len).map(|_| T::get(&mut at)).collect()
    } }
}
/// A Map<str, str>, in the order it was filled
pub struct Pairs(pub Vec<(String, String)>);
impl<'a> Get for Fields<'a> {
    fn ty() -> Ty { Pairs::ty() }
    unsafe fn get(a: &mut Args) -> Self { unsafe { let m = *a.next(1) as *const Map; Fields(if m.is_null() { vec![] } else { runtime::map_pairs(m) }) } }
}
pub struct Fields<'a>(pub Vec<(&'a str, &'a str)>);
impl<T: Get> Get for Option<T> {
    fn ty() -> Ty { Ty::Opt(Box::new(T::ty())) }
    unsafe fn get(a: &mut Args) -> Self { unsafe { if *a.next(1) != 0 { Some(T::get(a)) } else { T::skip(a); None } } }
}

/// An object of the runtime that the program holds, such as an open database
pub struct Obj<'a, T>(pub &'a T);
impl<T> std::ops::Deref for Obj<'_, T> { type Target = T; fn deref(&self) -> &T { self.0 } }
fn native_ty() -> Ty { Ty::Handle(Hk::Native, Box::new(Ty::Void)) }
impl<T: Send + Sync + 'static> Get for Obj<'_, T> {
    fn ty() -> Ty { native_ty() }
    unsafe fn get(a: &mut Args) -> Self { unsafe { Obj(crate::tasks::native(*a.next(1) as *const Handle).downcast_ref().expect("an object of another library")) } }
    unsafe fn skip(a: &mut Args) { unsafe { a.next(1); } }
}

// ---------------------------------------------------------------- results

/// Gives an object to the program. It is dropped when nobody holds it any more.
pub struct New<T>(pub T);
impl<T: Send + Sync + 'static> Put for New<T> { fn ty() -> Ty { native_ty() } unsafe fn put(self, out: *mut u64) { unsafe { *out = crate::tasks::new_native(Box::new(self.0)) as u64 } } }

impl Put for () { fn ty() -> Ty { Ty::Void } fn slots() -> usize { 0 } unsafe fn put(self, _: *mut u64) {} }
impl Put for i64 { fn ty() -> Ty { Ty::Int } unsafe fn put(self, out: *mut u64) { unsafe { *out = self as u64 } } }
impl Put for usize { fn ty() -> Ty { Ty::Int } unsafe fn put(self, out: *mut u64) { unsafe { *out = self as u64 } } }
impl Put for f64 { fn ty() -> Ty { Ty::Float } unsafe fn put(self, out: *mut u64) { unsafe { *out = self.to_bits() } } }
impl Put for bool { fn ty() -> Ty { Ty::Bool } unsafe fn put(self, out: *mut u64) { unsafe { *(out as *mut u8) = self as u8 } } }
impl Put for u8 {
    fn ty() -> Ty { Ty::Byte }
    unsafe fn put(self, out: *mut u64) { unsafe { *(out as *mut u8) = self } }
    unsafe fn list(v: Vec<u8>) -> *mut List { unsafe {
        let (l, d) = (rt_list_new(0), Desc { slots: 1, heap: false, kind: Kind::Byte });
        grow(l, &d, v.len() as i64);
        std::ptr::copy_nonoverlapping(v.as_ptr(), (*l).data as *mut u8, v.len());
        (*l).len = v.len() as i64;
        l
    } }
}
impl Put for String { fn ty() -> Ty { Ty::Str } fn slots() -> usize { 3 } unsafe fn put(self, out: *mut u64) { unsafe { *(out as *mut Str) = Str::new(self) } } }
impl Put for &str { fn ty() -> Ty { Ty::Str } fn slots() -> usize { 3 } unsafe fn put(self, out: *mut u64) { unsafe { *(out as *mut Str) = Str::new(self.to_string()) } } }
impl<T: Put> Put for Vec<T> { fn ty() -> Ty { Ty::List(Box::new(T::ty())) } unsafe fn put(self, out: *mut u64) { unsafe { *out = T::list(self) as u64 } } }
impl Put for Pairs {
    fn ty() -> Ty { Ty::Map(Box::new(Ty::Str), Box::new(Ty::Str)) }
    unsafe fn put(self, out: *mut u64) { unsafe { *out = runtime::new_map(self.0) as u64 } }
}
impl<T: Put> Put for Option<T> {
    fn ty() -> Ty { Ty::Opt(Box::new(T::ty())) }
    fn slots() -> usize { 1 + T::slots() }
    unsafe fn put(self, out: *mut u64) { unsafe { if let Some(v) = self { *out = 1; v.put(out.add(1)); } } }
}
impl<T: Put> Put for Result<T, String> {
    fn ty() -> Ty { Ty::Res(Box::new(T::ty()), Box::new(Ty::Str)) }
    fn slots() -> usize { 4 + T::slots() }
    unsafe fn put(self, out: *mut u64) { unsafe { match self { Ok(v) => { *out = 1; v.put(out.add(1)) } Err(e) => e.put(out.add(1 + T::slots())) } } }
}
macro_rules! tuple { ($($t:ident $i:tt),*) => {
    impl<$($t: Get),*> Get for ($($t),*) { fn ty() -> Ty { Ty::Tuple(vec![$($t::ty()),*]) } unsafe fn get(a: &mut Args) -> Self { unsafe { ($($t::get(a)),*) } } }
    impl<$($t: Put),*> Put for ($($t),*) {
        fn ty() -> Ty { Ty::Tuple(vec![$($t::ty()),*]) }
        fn slots() -> usize { 0 $(+ $t::slots())* }
        #[allow(unused_assignments)]
        unsafe fn put(self, out: *mut u64) { unsafe { let mut at = 0; $(self.$i.put(out.add(at)); at += $t::slots();)* } }
    }
} }
tuple!(A 0, B 1);
tuple!(A 0, B 1, C 2);
tuple!(A 0, B 1, C 2, D 3);
tuple!(A 0, B 1, C 2, D 3, E 4);
tuple!(A 0, B 1, C 2, D 3, E 4, F 5);
tuple!(A 0, B 1, C 2, D 3, E 4, F 5, G 6);
tuple!(A 0, B 1, C 2, D 3, E 4, F 5, G 6, H 7);
pub unsafe fn put_list<T: Put>(v: Vec<T>) -> *mut List { unsafe { T::list(v) } }
