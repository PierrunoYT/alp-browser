// Copyright (C) 2026 PierrunoYT
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional permission under GPLv3 section 7: see LICENSE-EXCEPTION.md.

//! Reads databases of other browsers with the SQLite that every system has.

use std::{
    ffi::{CStr, CString, c_char, c_int, c_void},
    io,
    path::Path,
    ptr, slice,
};

const OK: c_int = 0;
const ROW: c_int = 100;
const DONE: c_int = 101;
const OPEN_READWRITE: c_int = 2;

#[cfg_attr(windows, link(name = "winsqlite3"))]
#[cfg_attr(not(windows), link(name = "sqlite3"))]
unsafe extern "system" {
    fn sqlite3_open_v2(file: *const c_char, database: *mut *mut c_void, flags: c_int, system: *const c_char) -> c_int;
    fn sqlite3_close(database: *mut c_void) -> c_int;
    fn sqlite3_errmsg(database: *mut c_void) -> *const c_char;
    fn sqlite3_prepare_v2(
        database: *mut c_void,
        query: *const c_char,
        length: c_int,
        statement: *mut *mut c_void,
        rest: *mut *const c_char,
    ) -> c_int;
    fn sqlite3_step(statement: *mut c_void) -> c_int;
    fn sqlite3_column_text(statement: *mut c_void, column: c_int) -> *const u8;
    fn sqlite3_column_bytes(statement: *mut c_void, column: c_int) -> c_int;
    fn sqlite3_column_int64(statement: *mut c_void, column: c_int) -> i64;
    fn sqlite3_finalize(statement: *mut c_void) -> c_int;
}

pub struct Database(*mut c_void);

/// The current row of a query.
pub struct Row(*mut c_void);

impl Row {
    /// Empty for `NULL`.
    pub fn text(&self, column: c_int) -> String {
        // SAFETY: SQLite keeps the text until the next step, and tells its length after making it.
        unsafe {
            let text = sqlite3_column_text(self.0, column);
            if text.is_null() {
                return String::new();
            }
            let length = sqlite3_column_bytes(self.0, column) as usize;
            String::from_utf8_lossy(slice::from_raw_parts(text, length)).into_owned()
        }
    }

    pub fn number(&self, column: c_int) -> i64 {
        // SAFETY: The statement is on a row.
        unsafe { sqlite3_column_int64(self.0, column) }
    }
}

impl Database {
    /// Opens a copy of a database. It may be changed, as what is in its log goes into the file.
    pub fn open(copy: &Path) -> io::Result<Self> {
        // SQLite wants UTF-8 on Windows, and passes the bytes on to the other systems as they are.
        let file = CString::new(copy.as_os_str().as_encoded_bytes())?;
        let mut database = Self(ptr::null_mut());
        // SAFETY: Both pointers are valid. SQLite makes a database for the message of an error, too.
        let result = unsafe { sqlite3_open_v2(file.as_ptr(), &mut database.0, OPEN_READWRITE, ptr::null()) };
        if result == OK { Ok(database) } else { Err(database.error()) }
    }

    fn error(&self) -> io::Error {
        // SAFETY: SQLite accepts null here, and its message is valid until the next call.
        io::Error::other(unsafe { CStr::from_ptr(sqlite3_errmsg(self.0)) }.to_string_lossy().into_owned())
    }

    /// Calls `each` for all rows of the answer.
    pub fn query(&self, query: &str, mut each: impl FnMut(&Row)) -> io::Result<()> {
        let query = CString::new(query)?;
        let mut statement = ptr::null_mut();
        // SAFETY: The database is open, and the query ends with a zero.
        let result = unsafe { sqlite3_prepare_v2(self.0, query.as_ptr(), -1, &mut statement, ptr::null_mut()) };
        if result != OK {
            return Err(self.error());
        }
        let row = Row(statement);
        let result = loop {
            // SAFETY: The statement is valid until it is finalized below.
            match unsafe { sqlite3_step(statement) } {
                ROW => each(&row),
                DONE => break Ok(()),
                _ => break Err(self.error()),
            }
        };
        // SAFETY: Nothing uses the statement after this.
        unsafe { sqlite3_finalize(statement) };
        result
    }
}

impl Drop for Database {
    fn drop(&mut self) {
        // SAFETY: All statements are finalized. Null is fine.
        unsafe { sqlite3_close(self.0) };
    }
}
