//! Password protection for saved connection profiles.
//!
//! Passwords are encrypted with Windows DPAPI (per-user scope), then stored as
//! a hex string in `connections.json`. The encrypted value is never included
//! in exported connection files.

#[cfg(windows)]
pub fn protect(plaintext: &str) -> Result<String, String> {
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Cryptography::{
        CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData,
    };

    let bytes = plaintext.as_bytes();
    let input = CRYPT_INTEGER_BLOB {
        cbData: bytes.len() as u32,
        pbData: bytes.as_ptr() as *mut u8,
    };
    let mut output = CRYPT_INTEGER_BLOB::default();
    let ok = unsafe {
        CryptProtectData(
            &input,
            std::ptr::null(),
            std::ptr::null(),
            std::ptr::null(),
            std::ptr::null(),
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut output,
        )
    };
    if ok == 0 || output.pbData.is_null() {
        return Err("DPAPI 加密失败".into());
    }
    let protected = unsafe {
        std::slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec()
    };
    unsafe {
        LocalFree(output.pbData as *mut _);
    }
    Ok(to_hex(&protected))
}

#[cfg(windows)]
pub fn unprotect(token: &str) -> Result<String, String> {
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Cryptography::{
        CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptUnprotectData,
    };

    let bytes = from_hex(token).ok_or_else(|| "保存的密码格式不正确".to_string())?;
    let input = CRYPT_INTEGER_BLOB {
        cbData: bytes.len() as u32,
        pbData: bytes.as_ptr() as *mut u8,
    };
    let mut output = CRYPT_INTEGER_BLOB::default();
    let ok = unsafe {
        CryptUnprotectData(
            &input,
            std::ptr::null_mut(),
            std::ptr::null(),
            std::ptr::null(),
            std::ptr::null(),
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut output,
        )
    };
    if ok == 0 || output.pbData.is_null() {
        return Err("DPAPI 解密失败（可能不是当前 Windows 用户保存的密码）".into());
    }
    let plain = unsafe {
        std::slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec()
    };
    unsafe {
        LocalFree(output.pbData as *mut _);
    }
    String::from_utf8(plain).map_err(|_| "保存的密码不是有效文本".into())
}

#[cfg(not(windows))]
pub fn protect(_plaintext: &str) -> Result<String, String> {
    Err("密码加密目前只支持 Windows".into())
}

#[cfg(not(windows))]
pub fn unprotect(_token: &str) -> Result<String, String> {
    Err("密码解密目前只支持 Windows".into())
}

fn to_hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut text = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        text.push(DIGITS[(byte >> 4) as usize] as char);
        text.push(DIGITS[(byte & 0x0f) as usize] as char);
    }
    text
}

fn from_hex(text: &str) -> Option<Vec<u8>> {
    if !text.len().is_multiple_of(2) {
        return None;
    }
    let mut bytes = Vec::with_capacity(text.len() / 2);
    let chars = text.as_bytes();
    for pair in chars.as_chunks::<2>().0 {
        let high = hex_value(pair[0])?;
        let low = hex_value(pair[1])?;
        bytes.push((high << 4) | low);
    }
    Some(bytes)
}

fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_round_trip() {
        assert_eq!(from_hex("00ffA1").unwrap(), vec![0x00, 0xff, 0xa1]);
        assert_eq!(to_hex(&[0x00, 0xff, 0xa1]), "00ffa1");
        assert!(from_hex("abc").is_none());
        assert!(from_hex("zz").is_none());
    }

    #[cfg(windows)]
    #[test]
    fn dpapi_round_trip() {
        let token = protect("s3cret-密码").unwrap();
        assert_ne!(token, "s3cret-密码");
        assert_eq!(unprotect(&token).unwrap(), "s3cret-密码");
    }
}
