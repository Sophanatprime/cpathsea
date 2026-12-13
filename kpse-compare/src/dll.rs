use libloading::{
    os::windows::{self, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR, LOAD_LIBRARY_SEARCH_SYSTEM32},
    Library, Symbol,
};
use std::{
    ffi::{c_char, c_int, c_uint, c_void, CStr, CString},
    io,
    path::Path,
    ptr,
};

type Handle = *mut c_void;
type Text = *const c_char;
type New = unsafe extern "C" fn() -> Handle;
type Finish = unsafe extern "C" fn(Handle);
type Set = unsafe extern "C" fn(Handle, Text, Text);
type Init = unsafe extern "C" fn(Handle, Text, c_uint, Text, Text);
type Format = unsafe extern "C" fn(Handle, c_int) -> Text;
type Find = unsafe extern "C" fn(Handle, Text, c_int, c_int) -> *mut c_char;
type FindAll = unsafe extern "C" fn(Handle, Text, c_int, c_int, c_int) -> *mut *mut c_char;
type Glyph = unsafe extern "C" fn(Handle, Text, c_uint, c_int, *mut c_void) -> *mut c_char;
type Enable = unsafe extern "C" fn(Handle, c_int, c_int, c_int);
type Free = unsafe extern "C" fn(*mut c_void);

const LAST_FORMAT: c_int = 59;
const SRC_CMDLINE: c_int = 6;
pub const TEX: c_int = 26;
pub const DB: c_int = 9;

pub struct Libraries {
    kpse: Library,
    crt: Library,
}

impl Libraries {
    pub fn load(bin: &Path) -> Result<Self, libloading::Error> {
        // SAFETY: The caller selects a trusted x64 TeX Live installation. Its DLL
        // and dependencies are loaded only from that directory and System32.
        let kpse = unsafe {
            windows::Library::load_with_flags(
                bin.join("kpathsealibw64.dll"),
                LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32,
            )?
        };
        let crt = windows::Library::open_already_loaded("MSVCR100.dll")?;
        Ok(Self {
            kpse: kpse.into(),
            crt: crt.into(),
        })
    }

    pub fn api(&self) -> Result<Api<'_>, libloading::Error> {
        // SAFETY: The supported TeX Live x64 builds export these C signatures
        // and allocate results with MSVCR100. Symbols borrow their libraries.
        unsafe {
            Ok(Api {
                new: self.kpse.get(b"kpathsea_new")?,
                finish: self.kpse.get(b"kpathsea_finish")?,
                set_program: self.kpse.get(b"kpathsea_set_program_name")?,
                set_env: self.kpse.get(b"kpathsea_xputenv")?,
                init: self.kpse.get(b"kpathsea_init_prog")?,
                format: self.kpse.get(b"kpathsea_init_format")?,
                find: self.kpse.get(b"kpathsea_find_file")?,
                find_all: self.kpse.get(b"kpathsea_find_file_generic")?,
                glyph: self.kpse.get(b"kpathsea_find_glyph")?,
                enable: self.kpse.get(b"kpathsea_set_program_enabled")?,
                free: self.crt.get(b"free")?,
            })
        }
    }
}

pub struct Api<'lib> {
    new: Symbol<'lib, New>,
    finish: Symbol<'lib, Finish>,
    set_program: Symbol<'lib, Set>,
    set_env: Symbol<'lib, Set>,
    init: Symbol<'lib, Init>,
    format: Symbol<'lib, Format>,
    find: Symbol<'lib, Find>,
    find_all: Symbol<'lib, FindAll>,
    glyph: Symbol<'lib, Glyph>,
    enable: Symbol<'lib, Enable>,
    free: Symbol<'lib, Free>,
}

impl Api<'_> {
    pub fn start(&self, exe: &CStr, inputs: Option<&CString>) -> io::Result<Instance<'_>> {
        // SAFETY: The loaded constructor takes no arguments; check for allocation failure.
        let handle = unsafe { (self.new)() };
        if handle.is_null() {
            return Err(io::Error::other("kpathsea_new failed"));
        }
        let instance = Instance { api: self, handle };
        // SAFETY: This single-threaded runner owns the instance. These APIs copy
        // their C strings; the optional mode and fallback may both be NULL.
        unsafe {
            (self.set_program)(handle, exe.as_ptr(), c"kpsewhich".as_ptr());
            if let Some(value) = inputs {
                (self.set_env)(handle, c"TEXINPUTS".as_ptr(), value.as_ptr());
            }
            (self.init)(handle, c"KPSEWHICH".as_ptr(), 600, ptr::null(), ptr::null());
            for format in [0, 1, 2] {
                (self.enable)(handle, format, 0, SRC_CMDLINE);
            }
        }
        Ok(instance)
    }
}

pub struct Instance<'api> {
    api: &'api Api<'api>,
    handle: Handle,
}
impl Drop for Instance<'_> {
    fn drop(&mut self) {
        // SAFETY: The matching constructor produced this uniquely owned instance.
        unsafe {
            (self.api.finish)(self.handle);
        }
    }
}

impl Instance<'_> {
    pub fn path(&mut self, format: c_int) -> io::Result<&[u8]> {
        assert!(matches!(format, TEX | DB));
        // SAFETY: Valid format and live instance; the borrowed path belongs to the
        // instance and the mutable borrow excludes other calls while it is used.
        unsafe {
            let path = (self.api.format)(self.handle, format);
            if path.is_null() {
                return Err(io::Error::other("null format path"));
            }
            Ok(CStr::from_ptr(path).to_bytes())
        }
    }

    pub fn visit(&mut self, name: &CStr, all: bool, consume: impl FnMut(&[u8])) {
        self.lookup(name, TEX, None, all, consume)
    }

    pub fn lookup(
        &mut self,
        name: &CStr,
        format: c_int,
        dpi: Option<u32>,
        all: bool,
        mut consume: impl FnMut(&[u8]),
    ) {
        assert!((0..LAST_FORMAT).contains(&format));
        assert_eq!(dpi.is_some(), format < 3);
        // SAFETY: The instance and name are live. With all=true the returned
        // pointer array is NULL-terminated; otherwise find returns one owned
        // string or NULL. must_exist=false prevents any generator fallback.
        // For the three glyph formats, tex-glyph.c permits a NULL
        // metadata pointer. Generation is disabled at command-line priority.
        let results = unsafe {
            if let Some(dpi) = dpi {
                Results {
                    list: ptr::null_mut(),
                    single: (self.api.glyph)(
                        self.handle,
                        name.as_ptr(),
                        dpi,
                        format,
                        ptr::null_mut(),
                    ),
                    free: *self.api.free,
                }
            } else if all {
                Results {
                    list: (self.api.find_all)(self.handle, name.as_ptr(), format, 0, 1),
                    single: ptr::null_mut(),
                    free: *self.api.free,
                }
            } else {
                Results {
                    list: ptr::null_mut(),
                    single: (self.api.find)(self.handle, name.as_ptr(), format, 0),
                    free: *self.api.free,
                }
            }
        };
        if !results.list.is_null() {
            // SAFETY: Only the all-results API supplies a list, terminated by NULL.
            // Each string remains owned by results until after the callback.
            unsafe {
                let mut item = results.list;
                while !(*item).is_null() {
                    consume(CStr::from_ptr(*item).to_bytes());
                    item = item.add(1);
                }
            }
        } else if !results.single.is_null() {
            // SAFETY: Non-null owned C string, retained until results is dropped.
            consume(unsafe { CStr::from_ptr(results.single) }.to_bytes());
        }
    }
}

struct Results {
    list: *mut *mut c_char,
    single: *mut c_char,
    free: Free,
}
impl Drop for Results {
    fn drop(&mut self) {
        // SAFETY: All returned strings and the list itself are caller-owned
        // MSVCR100 allocations. Results never escapes the live DLL call scope.
        unsafe {
            if !self.list.is_null() {
                let mut item = self.list;
                while !(*item).is_null() {
                    (self.free)((*item).cast());
                    item = item.add(1);
                }
                (self.free)(self.list.cast());
            } else if !self.single.is_null() {
                (self.free)(self.single.cast());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cpathsea::FileFormat;

    #[test]
    fn format_ids_match_tex_live() {
        assert_eq!(FileFormat::Gf as c_int, 0);
        assert_eq!(FileFormat::Pk as c_int, 1);
        assert_eq!(FileFormat::AnyGlyph as c_int, 2);
        assert_eq!(FileFormat::TeX as c_int, TEX);
        assert_eq!(FileFormat::Db as c_int, DB);
        assert_eq!(FileFormat::BltXml as c_int, LAST_FORMAT - 1);
        assert_eq!(FileFormat::Woff as c_int, LAST_FORMAT);
    }
}
