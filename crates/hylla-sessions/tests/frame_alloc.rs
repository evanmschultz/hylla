//! A frame header is only a claim: the memory a frame costs must follow the
//! bytes that arrive, never the length the header names. Its own test binary,
//! because it counts every allocation the process makes.

#![cfg(unix)]

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering};

use hylla_sessions::proto::{self, MAX_FRAME, ProtoError, Tag};

struct Largest;

static LARGEST: AtomicUsize = AtomicUsize::new(0);

// SAFETY: every call forwards to the system allocator unchanged.
unsafe impl GlobalAlloc for Largest {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        LARGEST.fetch_max(layout.size(), Ordering::Relaxed);
        // SAFETY: the caller's contract passes straight through.
        unsafe { System.alloc(layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        LARGEST.fetch_max(layout.size(), Ordering::Relaxed);
        // SAFETY: the caller's contract passes straight through.
        unsafe { System.alloc_zeroed(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: the caller's contract passes straight through.
        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        LARGEST.fetch_max(new_size, Ordering::Relaxed);
        // SAFETY: the caller's contract passes straight through.
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

#[global_allocator]
static ALLOC: Largest = Largest;

#[test]
fn a_header_claiming_the_largest_frame_costs_only_what_arrives() {
    let mut wire = vec![Tag::Input as u8];
    wire.extend_from_slice(&MAX_FRAME.to_be_bytes());
    wire.extend_from_slice(b"0123456789");

    LARGEST.store(0, Ordering::Relaxed);
    let read = proto::read_frame(&mut &wire[..]);
    let largest = LARGEST.load(Ordering::Relaxed);

    assert!(matches!(read, Err(ProtoError::Truncated)), "{read:?}");
    assert!(
        largest < 1024 * 1024,
        "a {MAX_FRAME}-byte claim followed by 10 bytes allocated {largest} bytes at once"
    );
}
