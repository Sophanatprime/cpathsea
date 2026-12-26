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

pub(crate) fn equal(left: &str, right: &str) -> bool {
    if left == right {
        return true;
    }
    if left.is_ascii() && right.is_ascii() {
        return cfg!(windows) && left.eq_ignore_ascii_case(right);
    }
    key(left, cfg!(windows)) == key(right, cfg!(windows))
}

#[cfg(windows)]
pub(crate) fn long_path(
    path: std::path::PathBuf,
    file: Option<std::fs::File>,
) -> std::path::PathBuf {
    let file = file.or_else(|| open_for_spelling(&path));
    if file.is_some_and(|file| confirmed_spelling(&path, &file)) {
        path
    } else {
        component_path(path)
    }
}

#[cfg(windows)]
fn deep_drive_path(input: &[u8]) -> bool {
    matches!(input, [drive, b':', b'/' | b'\\', ..] if drive.is_ascii_alphabetic())
        && input
            .iter()
            .filter(|&&byte| matches!(byte, b'/' | b'\\'))
            .nth(3)
            .is_some()
}

#[cfg(windows)]
pub(crate) fn open_for_spelling(path: &std::path::Path) -> Option<std::fs::File> {
    use std::os::windows::fs::OpenOptionsExt;
    if !deep_drive_path(path.as_os_str().as_encoded_bytes()) {
        return None;
    }
    std::fs::OpenOptions::new().access_mode(0).open(path).ok()
}

#[cfg(windows)]
fn confirmed_spelling(path: &std::path::Path, file: &std::fs::File) -> bool {
    use std::os::windows::{ffi::OsStrExt, io::AsRawHandle};
    use windows_sys::Win32::Storage::FileSystem::{
        GetFinalPathNameByHandleW, FILE_NAME_NORMALIZED,
    };
    let mut buffer = [0u16; 512];
    // SAFETY: file owns the handle throughout the call; buffer holds the specified number of UTF-16 units.
    let len = unsafe {
        GetFinalPathNameByHandleW(
            file.as_raw_handle(),
            buffer.as_mut_ptr(),
            buffer.len() as u32,
            FILE_NAME_NORMALIZED,
        )
    } as usize;
    if len < 7 || len >= buffer.len() || buffer[..4] != [92, 92, 63, 92] {
        return false;
    }
    let drive = path.as_os_str().as_encoded_bytes()[0];
    (buffer[4] == u16::from(drive.to_ascii_uppercase())
        || buffer[4] == u16::from(drive.to_ascii_lowercase()))
        && path
            .as_os_str()
            .encode_wide()
            .skip(1)
            .map(|unit| {
                if unit == b'/' as u16 {
                    b'\\' as u16
                } else {
                    unit
                }
            })
            .eq(buffer[5..len].iter().copied())
}

#[cfg(all(test, windows))]
#[test]
fn only_deep_drive_paths_use_handle_check() {
    assert!(deep_drive_path(br"d:/texmf/tex/latex/base.cls"));
    assert!(deep_drive_path(br"D:\texmf/tex\latex/base.cls"));
    for path in [
        r"D:\texmf\plain.tex",
        r"D:texmf\tex\latex\base\article.cls",
        r".\texmf\tex\latex\base\article.cls",
        r"\\server\share\texmf\tex\latex\base\article.cls",
        r"\\?\D:\texmf\tex\latex\base\article.cls",
    ] {
        assert!(!deep_drive_path(path.as_bytes()), "{path}");
    }
}

#[cfg(windows)]
pub(crate) fn component_path(path: std::path::PathBuf) -> std::path::PathBuf {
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
