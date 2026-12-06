use std::{
    ffi::c_void,
    marker::PhantomData,
    ptr::{NonNull, null},
};

use windows_sys::core::{GUID, HRESULT};

use windows_sys::Win32::Foundation::RPC_E_CHANGED_MODE;
use windows_sys::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize};

use crate::Skip;

pub(crate) type Unknown = *mut c_void;

#[repr(C)]
pub(crate) struct UnknownVtbl {
    pub(crate) query_interface:
        unsafe extern "system" fn(Unknown, *const GUID, *mut Unknown) -> HRESULT,
    add_ref: unsafe extern "system" fn(Unknown) -> u32,
    release: unsafe extern "system" fn(Unknown) -> u32,
}

/// An owned COM interface reference returned by a Windows API.
pub(crate) struct Com {
    raw: NonNull<c_void>,
    table: NonNull<c_void>,
}

impl Com {
    /// Takes ownership of one successful COM output reference. A null output is
    /// not an interface, even if the OS returned a successful HRESULT.
    ///
    /// # Safety
    /// Any non-null output must be an owned reference to an interface with a
    /// COM vtable and must have been obtained while the apartment is active.
    pub(crate) unsafe fn from_raw(raw: Unknown) -> Result<Self, Skip> {
        let raw = NonNull::new(raw).ok_or(Skip::Malformed)?;
        let slot = raw.cast::<*mut c_void>().as_ptr();
        if !slot.is_aligned() {
            return Err(Skip::Malformed);
        }
        // SAFETY: a native COM interface starts with its vtable pointer.
        let table = NonNull::new(unsafe { slot.read() }).ok_or(Skip::Malformed)?;
        if !table.cast::<UnknownVtbl>().as_ptr().is_aligned() {
            return Err(Skip::Malformed);
        }
        Ok(Self { raw, table })
    }

    pub(crate) fn as_raw(&self) -> Unknown {
        self.raw.as_ptr()
    }

    /// # Safety
    /// T must describe the interface obtained from the OS or a base vtable
    /// prefix. The returned view borrows this owner.
    pub(crate) unsafe fn vtbl<T>(&self) -> &T {
        // SAFETY: COM vtables remain live for this interface reference; the
        // concrete layout is part of the caller's interface contract.
        unsafe { self.table.cast::<T>().as_ref() }
    }
}

impl Drop for Com {
    fn drop(&mut self) {
        // SAFETY: every COM interface inherits the first three IUnknown slots.
        unsafe { (self.vtbl::<UnknownVtbl>().release)(self.as_raw()) };
    }
}

/// Holds one COM initialization on its calling thread.
pub struct Apartment(PhantomData<*mut ()>);

impl Apartment {
    /// Keep the Windows codecs initialized across decodes on this thread.
    pub fn enter() -> Result<Option<Self>, Skip> {
        match unsafe { CoInitializeEx(null(), COINIT_MULTITHREADED as u32) } {
            result if result >= 0 => Ok(Some(Self(PhantomData))),
            // The caller has already initialized a different apartment.
            RPC_E_CHANGED_MODE => Ok(None),
            _ => Err(Skip::CodecUnavailable),
        }
    }
}

impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe { CoUninitialize() };
    }
}

#[cfg(test)]
mod tests {
    use std::{path::Path, ptr::null};

    use windows_sys::Win32::Foundation::{S_FALSE, S_OK};
    use windows_sys::Win32::System::Com::{
        COINIT_APARTMENTTHREADED, COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize,
    };

    fn fail_decodes() {
        assert!(
            crate::wic::decode_source(b"unrecognized image", (1, 1), crate::wic::Source::FullFrame)
                .is_err()
        );
        assert!(crate::mf::decode_frame(Path::new(""), 0).is_err());
    }

    #[test]
    fn decoders_balance_com_initialization_and_preserve_the_callers_apartment() {
        std::thread::spawn(|| unsafe {
            // A failed decode on a fresh thread must still allow it to enter an STA.
            fail_decodes();
            assert_eq!(
                CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32),
                S_OK
            );
            fail_decodes();
            assert_eq!(
                CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32),
                S_FALSE
            );
            CoUninitialize();
            CoUninitialize();

            // Each nested MTA initialization returns S_FALSE and needs its own release.
            assert_eq!(CoInitializeEx(null(), COINIT_MULTITHREADED as u32), S_OK);
            fail_decodes();
            CoUninitialize();
            assert_eq!(
                CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32),
                S_OK
            );
            CoUninitialize();
        })
        .join()
        .unwrap();
    }
}
