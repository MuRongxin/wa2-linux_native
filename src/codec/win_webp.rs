//! Optional Windows acceleration. The companion C bridge uses the public libwebp
//! header; if it is absent the existing dwebp / FFmpeg decoders still work.
use std::{ffi::c_void,os::windows::ffi::OsStrExt,path::Path,sync::OnceLock};
use super::{image::image_dimensions,tga::TgaImage};
type Decode=unsafe extern "C" fn(*const u8,usize,i32,i32,*mut u8,usize)->i32;
#[link(name="kernel32")]
unsafe extern "system" {fn LoadLibraryExW(name:*const u16, file:*mut c_void,flags:u32)->*mut c_void; fn GetProcAddress(h:*mut c_void,s:*const u8)->*mut c_void;}
fn bridge()->Option<Decode>{
    let path=std::env::current_exe().ok()?.with_file_name("wa2-webp-bridge.dll");
    let w:Vec<_>=path.as_os_str().encode_wide().chain(Some(0)).collect();
    // Resolve the optional bridge beside this executable, not via PATH/CWD.
    let h=unsafe{LoadLibraryExW(w.as_ptr(),std::ptr::null_mut(),0x900)};
    if h.is_null(){return None}
    let p=unsafe{GetProcAddress(h,b"wa2_decode_rgba_v1\0".as_ptr())};
    if p.is_null(){None}else{Some(unsafe{std::mem::transmute::<*mut c_void,Decode>(p)})}
}
pub(super) fn decode(path:&Path, resize:Option<(u32,u32)>)->Option<TgaImage>{
    static FN:OnceLock<Option<Decode>>=OnceLock::new();
    let run=(*FN.get_or_init(bridge))?;
    let (w,h)=resize.or_else(||image_dimensions(path))?;
    if !(1..=16383).contains(&w) || !(1..=16383).contains(&h){return None}
    let src=std::fs::read(path).ok()?;
    let bytes=(w as usize).checked_mul(h as usize)?.checked_mul(4)?;
    let mut rgba=Vec::new();rgba.try_reserve_exact(bytes).ok()?;rgba.resize(bytes,0);
    if unsafe{run(src.as_ptr(),src.len(),w as i32,h as i32,rgba.as_mut_ptr(),bytes)}==0{return None}
    Some(TgaImage{width:w,height:h,rgba})
}
