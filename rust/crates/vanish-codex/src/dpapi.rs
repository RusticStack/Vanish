//! Windows data protection: bytes only this user on this machine can read back.
#![allow(unsafe_code)]

use std::io;
use std::ptr;

use windows_sys::Win32::Foundation::LocalFree;
use windows_sys::Win32::Security::Cryptography::{
    CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
};

#[derive(Clone, Copy)]
enum Direction {
    Protect,
    Unprotect,
}

fn transform(input: &[u8], direction: Direction) -> io::Result<Vec<u8>> {
    let length = u32::try_from(input.len()).map_err(io::Error::other)?;
    let source = CRYPT_INTEGER_BLOB {
        cbData: length,
        // The API takes a mutable pointer but does not write through an input blob.
        pbData: input.as_ptr().cast_mut(),
    };
    let mut output = CRYPT_INTEGER_BLOB {
        cbData: 0,
        pbData: ptr::null_mut(),
    };
    // SAFETY: `source` points at `input`, alive for the call; every optional pointer is null,
    // and `output` is a valid place for the result.
    let succeeded = unsafe {
        match direction {
            Direction::Protect => CryptProtectData(
                &source,
                ptr::null(),
                ptr::null(),
                ptr::null(),
                ptr::null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            ),
            Direction::Unprotect => CryptUnprotectData(
                &source,
                ptr::null_mut(),
                ptr::null(),
                ptr::null(),
                ptr::null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            ),
        }
    };
    if succeeded == 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: on success the API returns `cbData` initialised bytes at `pbData`, which we
    // copy before freeing them once with `LocalFree` as documented.
    let bytes = unsafe {
        let bytes = std::slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec();
        LocalFree(output.pbData.cast());
        bytes
    };
    Ok(bytes)
}

pub(crate) fn protect(plain: &[u8]) -> io::Result<Vec<u8>> {
    transform(plain, Direction::Protect)
}

pub(crate) fn unprotect(sealed: &[u8]) -> io::Result<Vec<u8>> {
    transform(sealed, Direction::Unprotect)
}
