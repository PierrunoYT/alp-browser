// Copyright (C) 2026 PierrunoYT
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional permission under GPLv3 section 7: see LICENSE-EXCEPTION.md.

//! Watching a folder for new files.

use std::{
    error::Error,
    ffi::{c_int, c_void},
    fs::File,
    io,
    os::fd::{AsRawFd, FromRawFd, OwnedFd},
    path::Path,
    ptr, thread,
};

use tao::event_loop::EventLoopProxy;

use super::super::Sender;
use crate::UserEvent;

// From `sys/event.h`.
const EVFILT_VNODE: i16 = -4;
const EV_ADD: u16 = 0x1;
const EV_CLEAR: u16 = 0x20;
const NOTE_WRITE: u32 = 0x2;

#[repr(C)]
struct KernelEvent {
    ident: usize,
    filter: i16,
    flags: u16,
    fflags: u32,
    data: isize,
    udata: *mut c_void,
}

unsafe extern "C" {
    fn kqueue() -> c_int;
    fn kevent(
        queue: c_int,
        changes: *const KernelEvent,
        change_count: c_int,
        events: *mut KernelEvent,
        event_count: c_int,
        timeout: *const c_void,
    ) -> c_int;
}

/// The thread that watches ends with Alp.
pub struct FolderWatch;

/// Sends the event whenever a file appears in the folder, or goes.
pub fn watch_folder(
    folder: &Path,
    proxy: &EventLoopProxy<UserEvent>,
    event: fn() -> UserEvent,
) -> Result<FolderWatch, Box<dyn Error>> {
    let folder = File::open(folder)?;
    let queue = unsafe { kqueue() };
    if queue < 0 {
        return Err(io::Error::last_os_error().into());
    }
    let queue = unsafe { OwnedFd::from_raw_fd(queue) };
    let new_event = |flags| KernelEvent {
        ident: folder.as_raw_fd() as usize,
        filter: EVFILT_VNODE,
        flags,
        fflags: NOTE_WRITE,
        data: 0,
        udata: ptr::null_mut(),
    };
    let wanted = new_event(EV_ADD | EV_CLEAR);
    if unsafe { kevent(queue.as_raw_fd(), &wanted, 1, ptr::null_mut(), 0, ptr::null()) } < 0 {
        return Err(io::Error::last_os_error().into());
    }
    let sender = Sender(proxy.clone());
    thread::spawn(move || {
        // The folder must stay open.
        let (sender, _folder) = (sender, folder);
        loop {
            let mut found = KernelEvent {
                ident: 0,
                filter: 0,
                flags: 0,
                fflags: 0,
                data: 0,
                udata: ptr::null_mut(),
            };
            match unsafe { kevent(queue.as_raw_fd(), ptr::null(), 0, &mut found, 1, ptr::null()) } {
                1.. => {
                    let _ = sender.0.send_event(event());
                }
                _ if io::Error::last_os_error().kind() == io::ErrorKind::Interrupted => {}
                _ => {
                    eprintln!("alp: cannot watch a folder anymore: {}", io::Error::last_os_error());
                    break;
                }
            }
        }
    });
    Ok(FolderWatch)
}
