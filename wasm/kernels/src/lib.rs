//! The inner loops that decide how long a build takes, for WebAssembly SIMD. No bindings
//! generator: JavaScript copies the inputs into this memory and calls plain functions.
#![allow(clippy::too_many_arguments, clippy::missing_safety_doc)]

pub mod depth;
pub mod fuse;
pub mod matching;

#[no_mangle]
pub extern "C" fn alloc(bytes: usize) -> *mut u8 {
    let mut v: Vec<u64> = Vec::with_capacity(bytes / 8 + 2);
    let p = v.as_mut_ptr() as *mut u8;
    core::mem::forget(v);
    p
}

#[no_mangle]
pub unsafe extern "C" fn dealloc(p: *mut u8, bytes: usize) {
    drop(Vec::from_raw_parts(p as *mut u64, 0, bytes / 8 + 2));
}
