/* filename.rs: filename utils.

This file is a Rust rewrite of the https://tug.org/kpathsea/.

Copyright 2025-2026 Wenjian Chern.

Original C implementation:
  Copyright 1994, 1995, 1996, 1997, 2008, 2009, 2011, 2012, 2016,
            2017, 2018, 2019 Karl Berry.
  Copyright 1997-2005 Olaf Weber.

This library is free software; you can redistribute it and/or
modify it under the terms of the GNU Lesser General Public
License as published by the Free Software Foundation; either
version 2.1 of the License, or (at your option) any later version.

This library is distributed in the hope that it will be useful,
but WITHOUT ANY WARRANTY; without even the implied warranty of
MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.  See the GNU
Lesser General Public License for more details.

You should have received a copy of the GNU Lesser General Public License
along with this library; if not, see <http://www.gnu.org/licenses/>. */

pub(crate) fn key(value: &str, fold: bool) -> std::borrow::Cow<'_, str> {
    use std::borrow::Cow;
    if fold && value.chars().any(char::is_uppercase) {
        Cow::Owned(value.to_lowercase())
    } else {
        Cow::Borrowed(value)
    }
}

#[cfg(windows)]
pub(crate) fn long_path(path: std::path::PathBuf) -> std::path::PathBuf {
    use std::{
        ffi::OsString,
        os::windows::ffi::{OsStrExt, OsStringExt},
        path::Component,
    };
    use windows_sys::Win32::{
        Foundation::INVALID_HANDLE_VALUE,
        Storage::FileSystem::{FindClose, FindFirstFileW, WIN32_FIND_DATAW},
    };

    const SEP: u16 = std::path::MAIN_SEPARATOR as u16;
    const DOT: u16 = b'.' as u16;
    let prefix_len = match path.components().next() {
        Some(Component::Prefix(prefix)) => prefix.as_os_str().encode_wide().count(),
        _ => 0,
    };
    let mut input = Vec::with_capacity(path.as_os_str().len() + 1);
    input.extend(
        path.as_os_str()
            .encode_wide()
            .map(|ch| if ch == b'/' as u16 { SEP } else { ch }),
    );
    let mut result = Vec::with_capacity(input.len());
    result.extend_from_slice(&input[..prefix_len]);
    input.push(0);
    let mut data = WIN32_FIND_DATAW::default();
    let mut start = prefix_len;
    for end in prefix_len..input.len() {
        if input[end] != SEP && input[end] != 0 {
            continue;
        }
        let part = &input[start..end];
        if matches!(part, [] | [DOT] | [DOT, DOT]) {
            result.extend_from_slice(part);
        } else {
            input[end] = 0;
            // SAFETY: The UTF-16 prefix is NUL-terminated and data is writable for the call.
            let handle = unsafe { FindFirstFileW(input.as_ptr(), &mut data) };
            if handle == INVALID_HANDLE_VALUE {
                return path;
            }
            // SAFETY: This successful search returned a new handle, closed exactly once.
            unsafe { FindClose(handle) };
            let name = data.cFileName.split(|&ch| ch == 0).next().unwrap();
            result.extend_from_slice(name);
        }
        if end + 1 < input.len() {
            input[end] = SEP;
            result.push(SEP);
        }
        start = end + 1;
    }
    if result == input[..input.len() - 1] {
        path
    } else {
        OsString::from_wide(&result).into()
    }
}
