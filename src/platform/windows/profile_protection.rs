use std::{io, ptr, slice};

use anyhow::{Context, Result, ensure};
use windows_sys::Win32::{
    Foundation::LocalFree,
    Security::Cryptography::{
        CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
    },
};

pub(crate) fn protect_profiles(bytes: &[u8]) -> Result<Vec<u8>> {
    transform(bytes, true).context("Windows не удалось зашифровать профили")
}

pub(crate) fn unprotect_profiles(bytes: &[u8]) -> Result<Vec<u8>> {
    transform(bytes, false).context("Windows не удалось расшифровать профили")
}

fn transform(bytes: &[u8], encrypt: bool) -> Result<Vec<u8>> {
    ensure!(!bytes.is_empty(), "Пустые данные профилей");
    let input = CRYPT_INTEGER_BLOB {
        cbData: bytes.len().try_into()?,
        pbData: bytes.as_ptr().cast_mut(),
    };
    let mut output = CRYPT_INTEGER_BLOB::default();
    // DPAPI reads the input blob and allocates its output with LocalAlloc.
    let success = unsafe {
        if encrypt {
            CryptProtectData(
                &input,
                ptr::null(),
                ptr::null(),
                ptr::null(),
                ptr::null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        } else {
            CryptUnprotectData(
                &input,
                ptr::null_mut(),
                ptr::null(),
                ptr::null(),
                ptr::null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        }
    };
    if success == 0 {
        return Err(io::Error::last_os_error().into());
    }
    // On success the output buffer belongs to this caller until LocalFree.
    let result = unsafe {
        let bytes = slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec();
        LocalFree(output.pbData.cast());
        bytes
    };
    Ok(result)
}
