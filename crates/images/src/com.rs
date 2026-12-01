use std::{marker::PhantomData, ptr::null};

use windows_sys::Win32::Foundation::RPC_E_CHANGED_MODE;
use windows_sys::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize};

use crate::Skip;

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
