//! The little that is needed to call COM objects that `windows-sys` only knows by name.

use std::ffi::c_void;
use windows_sys::core::GUID;

/// A COM object, which `windows-sys` has no types for.
pub struct Com(pub *mut c_void);

impl Com {
    /// The function at this place in the object's table.
    ///
    /// # Safety
    /// `F` must be the type of that function.
    pub unsafe fn method<F: Copy>(&self, index: usize) -> F {
        let table = *(self.0 as *const *const *const c_void);
        std::mem::transmute_copy(&*table.add(index))
    }

    /// The object that `make` hands out, if it does.
    pub unsafe fn from(make: impl FnOnce(*mut *mut c_void) -> i32) -> Option<Self> {
        let mut out = std::ptr::null_mut();
        let code = make(&mut out);
        // Not `then_some`, which would make and release one even without an object.
        (code >= 0 && !out.is_null()).then(|| Self(out))
    }

    /// The same object, seen as something else.
    pub unsafe fn query(&self, id: &GUID) -> Option<Self> {
        type Query = unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> i32;
        let query: Query = self.method(0);
        Self::from(|out| query(self.0, id, out))
    }

    /// One of the many functions that only fill in a number.
    pub unsafe fn number(&self, index: usize) -> Option<u32> {
        let mut out = 0u32;
        let f: unsafe extern "system" fn(*mut c_void, *mut u32) -> i32 = self.method(index);
        (f(self.0, &mut out) >= 0).then_some(out)
    }

    /// One of the many functions that hand out the object with a number.
    pub unsafe fn item(&self, index: usize, n: u32) -> Option<Self> {
        let f: unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> i32 =
            self.method(index);
        Self::from(|out| f(self.0, n, out))
    }
}

impl Drop for Com {
    fn drop(&mut self) {
        unsafe {
            let release: unsafe extern "system" fn(*mut c_void) -> u32 = self.method(2);
            release(self.0);
        }
    }
}
