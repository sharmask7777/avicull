//! # macOS CloudStorage Backend
//!
//! Implements [`StorageBackend`] for macOS FileProvider-backed cloud folders
//! (iCloud Drive, OneDrive, Dropbox, Google Drive), supporting on-demand
//! hydration and native `NSFileManager` eviction.

use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Command;

use super::local::LocalVolumeBackend;
use super::{retry_io_twice, FileLocality, StorageBackend, StorageKind};

/// macOS CloudStorage provider (OneDrive, Dropbox, Google Drive, iCloud via FileProvider).
#[derive(Debug, Default, Clone, Copy)]
pub struct MacOSCloudStorageBackend;

impl MacOSCloudStorageBackend {
    /// Creates a new [`MacOSCloudStorageBackend`] instance.
    #[must_use]
    pub fn new() -> Self {
        Self
    }
}

impl StorageBackend for MacOSCloudStorageBackend {
    fn kind(&self) -> StorageKind {
        StorageKind::MacOSCloudStorage
    }

    fn inspect_locality(&self, path: &Path) -> std::io::Result<FileLocality> {
        LocalVolumeBackend.inspect_locality(path)
    }

    fn materialize(&self, path: &Path) -> std::io::Result<PathBuf> {
        retry_io_twice(|| {
            File::open(path).and_then(|mut f| {
                let mut buf = [0u8; 4096];
                let _ = f.read(&mut buf)?;
                Ok(path.to_path_buf())
            })
        })
    }

    fn evict(&self, path: &Path) -> std::io::Result<()> {
        #[cfg(target_os = "macos")]
        {
            #[allow(unsafe_code)]
            let native_res = unsafe { macos_evict_ubiquitous_item(path) };
            if let Ok(()) = native_res {
                return Ok(());
            }

            let path_str = path.to_string_lossy();
            if path_str.contains("/Library/Mobile Documents/com~apple~CloudDocs") {
                let status = Command::new("brctl")
                    .arg("evict")
                    .arg(path)
                    .stdout(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null())
                    .status();

                match status {
                    Ok(s) if s.success() => return Ok(()),
                    Ok(s) => {
                        return Err(std::io::Error::other(format!(
                            "brctl evict failed with exit status: {s}"
                        )))
                    }
                    Err(e) => return Err(e),
                }
            }

            // Return the native NSFileManager error if eviction failed, avoiding invalid CLI usage calls.
            native_res
        }

        #[cfg(not(target_os = "macos"))]
        {
            let _ = path;
            Ok(())
        }
    }

    fn rename_asset(&self, src: &Path, dst: &Path) -> std::io::Result<()> {
        std::fs::rename(src, dst)
    }
}

#[cfg(target_os = "macos")]
#[allow(unsafe_code)]
unsafe fn macos_evict_ubiquitous_item(path: &Path) -> std::io::Result<()> {
    use std::ffi::CString;

    #[link(name = "objc")]
    extern "C" {
        fn objc_getClass(name: *const libc::c_char) -> *mut libc::c_void;
        fn sel_registerName(name: *const libc::c_char) -> *mut libc::c_void;
        fn objc_autoreleasePoolPush() -> *mut libc::c_void;
        fn objc_autoreleasePoolPop(pool: *mut libc::c_void);
    }

    struct AutoreleasePool(*mut libc::c_void);
    impl Drop for AutoreleasePool {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe { objc_autoreleasePoolPop(self.0) };
            }
        }
    }
    type MsgSendFn =
        unsafe extern "C" fn(*mut libc::c_void, *mut libc::c_void) -> *mut libc::c_void;
    type MsgSend1Fn = unsafe extern "C" fn(
        *mut libc::c_void,
        *mut libc::c_void,
        *mut libc::c_void,
    ) -> *mut libc::c_void;
    type MsgSend2BoolFn = unsafe extern "C" fn(
        *mut libc::c_void,
        *mut libc::c_void,
        *mut libc::c_void,
        *mut *mut libc::c_void,
    ) -> bool;
    type Utf8Fn = unsafe extern "C" fn(*mut libc::c_void, *mut libc::c_void) -> *const libc::c_char;

    let _pool = AutoreleasePool(objc_autoreleasePoolPush());

    let objc_msgsend_sym = libc::dlsym(libc::RTLD_DEFAULT, c"objc_msgSend".as_ptr().cast());
    if objc_msgsend_sym.is_null() {
        return Err(std::io::Error::other("objc_msgSend not found"));
    }

    let objc_msg_send: MsgSendFn = std::mem::transmute(objc_msgsend_sym);
    let objc_msg_send1: MsgSend1Fn = std::mem::transmute(objc_msgsend_sym);
    let objc_msg_send2_bool: MsgSend2BoolFn = std::mem::transmute(objc_msgsend_sym);

    let ns_file_manager_class = objc_getClass(c"NSFileManager".as_ptr().cast());
    if ns_file_manager_class.is_null() {
        return Err(std::io::Error::other("NSFileManager class not found"));
    }
    let default_manager_sel = sel_registerName(c"defaultManager".as_ptr().cast());
    let file_manager = objc_msg_send(ns_file_manager_class, default_manager_sel);
    if file_manager.is_null() {
        return Err(std::io::Error::other("defaultManager returned null"));
    }

    let ns_string_class = objc_getClass(c"NSString".as_ptr().cast());
    if ns_string_class.is_null() {
        return Err(std::io::Error::other("NSString class not found"));
    }
    let string_sel = sel_registerName(c"stringWithUTF8String:".as_ptr().cast());
    let c_path = CString::new(path.to_string_lossy().as_bytes())
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidInput, e))?;
    let ns_path = objc_msg_send1(ns_string_class, string_sel, c_path.as_ptr() as *mut _);
    if ns_path.is_null() {
        return Err(std::io::Error::other(
            "NSString stringWithUTF8String: returned null",
        ));
    }

    let ns_url_class = objc_getClass(c"NSURL".as_ptr().cast());
    if ns_url_class.is_null() {
        return Err(std::io::Error::other("NSURL class not found"));
    }
    let url_sel = sel_registerName(c"fileURLWithPath:".as_ptr().cast());
    let ns_url = objc_msg_send1(ns_url_class, url_sel, ns_path);
    if ns_url.is_null() {
        return Err(std::io::Error::other(
            "NSURL fileURLWithPath: returned null",
        ));
    }

    let evict_sel = sel_registerName(c"evictUbiquitousItemAtURL:error:".as_ptr().cast());
    let mut error: *mut libc::c_void = std::ptr::null_mut();
    let success = objc_msg_send2_bool(file_manager, evict_sel, ns_url, &raw mut error);

    if success {
        Ok(())
    } else {
        let err_desc = if error.is_null() {
            "unknown error".to_string()
        } else {
            let desc_sel = sel_registerName(c"localizedDescription".as_ptr().cast());
            let desc_obj = objc_msg_send(error, desc_sel);
            if desc_obj.is_null() {
                "unknown error".to_string()
            } else {
                let utf8_sel = sel_registerName(c"UTF8String".as_ptr().cast());
                let get_utf8: Utf8Fn = std::mem::transmute(objc_msgsend_sym);
                let c_str = get_utf8(desc_obj, utf8_sel);
                if c_str.is_null() {
                    "unknown error".to_string()
                } else {
                    std::ffi::CStr::from_ptr(c_str)
                        .to_string_lossy()
                        .into_owned()
                }
            }
        };

        Err(std::io::Error::other(format!(
            "NSFileManager evict returned false for {}: {}",
            path.display(),
            err_desc
        )))
    }
}
