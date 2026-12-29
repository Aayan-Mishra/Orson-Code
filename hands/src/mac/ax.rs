//! The parts of Apple's accessibility interface that are needed here, which the crates don't have.

use objc2_core_foundation::{CFArray, CFBoolean, CFDictionary, CFNumber, CFRetained, CFString, CFType, CFURL, CGPoint, CGSize, ConcreteType};
use std::ffi::c_void;
use std::ptr::{NonNull, null};

#[link(name = "ApplicationServices", kind = "framework")]
unsafe extern "C" {
    fn AXIsProcessTrustedWithOptions(options: *const CFDictionary) -> u8;
    fn AXUIElementCreateApplication(pid: i32) -> *mut CFType;
    fn AXUIElementCopyAttributeValue(e: &CFType, name: &CFString, out: *mut *const CFType) -> i32;
    fn AXUIElementCopyMultipleAttributeValues(e: &CFType, names: &CFArray, options: u32, out: *mut *const CFArray) -> i32;
    fn AXUIElementSetAttributeValue(e: &CFType, name: &CFString, value: &CFType) -> i32;
    fn AXUIElementIsAttributeSettable(e: &CFType, name: &CFString, out: *mut u8) -> i32;
    fn AXUIElementCopyActionNames(e: &CFType, out: *mut *const CFArray) -> i32;
    fn AXUIElementPerformAction(e: &CFType, name: &CFString) -> i32;
    fn AXUIElementSetMessagingTimeout(e: &CFType, seconds: f32) -> i32;
    fn AXValueCreate(kind: u32, value: *const c_void) -> *mut CFType;
    fn AXValueGetValue(v: &CFType, kind: u32, out: *mut c_void) -> u8;
    fn AXValueGetTypeID() -> usize;
    fn AXUIElementGetTypeID() -> usize;
    fn CFGetTypeID(v: &CFType) -> usize;
}
const POINT: u32 = 1;
const SIZE: u32 = 2;
const RANGE: u32 = 4;
/// It took the app too long to answer. That happens when a button opens something, so it was pressed.
const LATE: i32 = -25204;

pub fn trusted(ask: bool) -> bool {
    let (k, v) = (CFString::from_static_str("AXTrustedCheckOptionPrompt"), CFBoolean::new(ask));
    let options = CFDictionary::<CFString, CFBoolean>::from_slices(&[&*k], &[v]);
    // SAFETY: a dictionary with the one option it knows.
    unsafe { AXIsProcessTrustedWithOptions((&raw const *options).cast()) != 0 }
}

/// Something in an app: the app itself, a window, a button.
#[derive(Clone)]
pub struct El(CFRetained<CFType>);
pub type Value = CFRetained<CFType>;
/// SAFETY: `p` came from a function that hands over what it returns, or is null.
unsafe fn owned<T: objc2_core_foundation::Type>(p: *const T) -> Option<CFRetained<T>> { NonNull::new(p.cast_mut()).map(|p| unsafe { CFRetained::from_raw(p) }) }

impl PartialEq for El { fn eq(&self, o: &El) -> bool { self.0 == o.0 } }
impl El {
    pub fn app(pid: i32) -> Option<El> {
        let e = El(unsafe { owned(AXUIElementCreateApplication(pid)) }?);
        // An app that hangs shouldn't take Orson along.
        unsafe { AXUIElementSetMessagingTimeout(&e.0, 2.0) };
        Some(e)
    }
    fn from(v: Value) -> Option<El> { (unsafe { CFGetTypeID(&v) == AXUIElementGetTypeID() }).then_some(El(v)) }
    pub fn get(&self, name: &'static str) -> Option<Value> {
        let mut out = null();
        let r = unsafe { AXUIElementCopyAttributeValue(&self.0, &CFString::from_static_str(name), &mut out) };
        let v = unsafe { owned(out) };
        if r == 0 { v } else { None }
    }
    /// All of these at once, which is a lot quicker than one by one.
    pub fn all(&self, names: &CFArray) -> Vec<Option<Value>> {
        let mut out = null();
        if unsafe { AXUIElementCopyMultipleAttributeValues(&self.0, names, 0, &mut out) } != 0 { return vec![]; }
        let Some(list) = (unsafe { owned(out) }) else { return vec![] };
        values(&list).into_iter().map(Some).collect()
    }
    pub fn el(&self, name: &'static str) -> Option<El> { self.get(name).and_then(El::from) }
    pub fn els(&self, name: &'static str) -> Vec<El> { self.get(name).map(|v| els(&v)).unwrap_or_default() }
    pub fn text(&self, name: &'static str) -> String { self.get(name).map(|v| text(&v)).unwrap_or_default() }
    pub fn yes(&self, name: &'static str) -> bool { self.get(name).is_some_and(|v| yes(&v)) }
    pub fn set(&self, name: &'static str, v: &CFType) -> bool { unsafe { AXUIElementSetAttributeValue(&self.0, &CFString::from_static_str(name), v) == 0 } }
    pub fn turn(&self, name: &'static str, on: bool) -> bool { self.set(name, CFBoolean::new(on).as_ref()) }
    pub fn write(&self, name: &'static str, s: &str) -> bool { self.set(name, CFString::from_str(s).as_ref()) }
    pub fn can_set(&self, name: &'static str) -> bool { let mut out = 0; unsafe { AXUIElementIsAttributeSettable(&self.0, &CFString::from_static_str(name), &mut out) == 0 && out != 0 } }
    pub fn select(&self, from: isize, len: isize) -> bool {
        let r = [from, len];
        // SAFETY: a CFRange is two of these.
        unsafe { owned(AXValueCreate(RANGE, r.as_ptr().cast())) }.is_some_and(|v| self.set("AXSelectedTextRange", &v))
    }
    pub fn actions(&self) -> Vec<String> {
        let mut out = null();
        if unsafe { AXUIElementCopyActionNames(&self.0, &mut out) } != 0 { return vec![]; }
        unsafe { owned(out) }.map(|l| values(&l).iter().map(|v| text(v)).collect()).unwrap_or_default()
    }
    pub fn act(&self, name: &str) -> bool { matches!(unsafe { AXUIElementPerformAction(&self.0, &CFString::from_str(name)) }, 0 | LATE) }
    pub fn at(&self) -> [f64; 4] { place(self.get("AXPosition").as_deref(), self.get("AXSize").as_deref()) }
}

pub fn names(list: &[&'static str]) -> CFRetained<CFArray> {
    let all: Vec<CFRetained<CFString>> = list.iter().map(|n| CFString::from_static_str(n)).collect();
    let array = CFArray::<CFString>::from_retained_objects(&all);
    // SAFETY: an array of strings is an array.
    unsafe { CFRetained::cast_unchecked(array) }
}
fn values(list: &CFArray) -> Vec<Value> {
    // SAFETY: what these arrays hold are always CoreFoundation's own kind of objects.
    let list: &CFArray<CFType> = unsafe { &*(&raw const *list).cast() };
    list.to_vec()
}
fn as_a<T: ConcreteType>(v: &CFType) -> Option<&T> { v.downcast_ref::<T>() }
pub fn els(v: &CFType) -> Vec<El> { as_a::<CFArray>(v).map(|l| values(l).into_iter().filter_map(El::from).collect()).unwrap_or_default() }
pub fn yes(v: &CFType) -> bool { as_a::<CFBoolean>(v).is_some_and(|b| b.as_bool()) || as_a::<CFNumber>(v).and_then(|n| n.as_i64()).is_some_and(|n| n != 0) }
/// Whatever it is, in words.
pub fn text(v: &CFType) -> String {
    if let Some(s) = as_a::<CFString>(v) { return s.to_string(); }
    if let Some(b) = as_a::<CFBoolean>(v) { return if b.as_bool() { "1" } else { "0" }.into(); }
    if let Some(n) = as_a::<CFNumber>(v) { return n.as_f64().map(|n| if n.fract() == 0.0 { format!("{n:.0}") } else { format!("{}", (n * 1e4).round() / 1e4) }).unwrap_or_default(); }
    if let Some(u) = as_a::<CFURL>(v) { return u.string().to_string(); }
    String::new()
}
pub fn place(at: Option<&CFType>, size: Option<&CFType>) -> [f64; 4] {
    let (mut p, mut s) = (CGPoint { x: 0.0, y: 0.0 }, CGSize { width: 0.0, height: 0.0 });
    let is = |v: &CFType| unsafe { CFGetTypeID(v) == AXValueGetTypeID() };
    // SAFETY: each only writes if the value is of that kind.
    unsafe {
        if let Some(v) = at.filter(|v| is(v)) { AXValueGetValue(v, POINT, (&raw mut p).cast()); }
        if let Some(v) = size.filter(|v| is(v)) { AXValueGetValue(v, SIZE, (&raw mut s).cast()); }
    }
    [p.x, p.y, s.width, s.height]
}
