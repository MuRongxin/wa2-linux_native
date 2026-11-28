//! Loads the Windows runtime DLLs only from the executable's directory.
//! The engine owns their function pointers for the process lifetime.
use std::ffi::{c_char, c_int, c_void, CStr};
use std::os::windows::ffi::OsStrExt;
use std::sync::OnceLock;

#[link(name = "kernel32")]
unsafe extern "system" {
    fn LoadLibraryExW(path: *const u16, file: *mut c_void, flags: u32) -> *mut c_void;
    #[link_name = "GetProcAddress"]
    pub(crate) fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
}

pub(crate) unsafe fn dlopen(name: *const c_char, _flags: c_int) -> *mut c_void {
    static SDL: OnceLock<usize> = OnceLock::new();
    static FT: OnceLock<usize> = OnceLock::new();
    let (filename, loaded) = match CStr::from_ptr(name).to_bytes() {
        b"SDL2.dll" => ("SDL2.dll", &SDL),
        b"freetype.dll" => ("freetype.dll", &FT),
        _ => return std::ptr::null_mut(),
    };
    *loaded.get_or_init(|| {
        let Ok(exe) = std::env::current_exe() else { return 0; };
        let path: Vec<u16> = exe.with_file_name(filename).as_os_str().encode_wide().chain(Some(0)).collect();
        // SEARCH_DLL_LOAD_DIR | SEARCH_SYSTEM32: dependencies of FreeType may be siblings too.
        LoadLibraryExW(path.as_ptr(), std::ptr::null_mut(), 0x0900) as usize
    }) as *mut c_void
}
