use anyhow::{Context, Result, ensure};
use windows::{
    Win32::{
        Foundation::{HLOCAL, LocalFree},
        Security::Cryptography::{
            CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
        },
    },
    core::PCWSTR,
};
use zeroize::{Zeroize, Zeroizing};

struct WindowsBlob(CRYPT_INTEGER_BLOB);

impl Drop for WindowsBlob {
    fn drop(&mut self) {
        if !self.0.pbData.is_null() {
            // Successful DPAPI calls transfer ownership of this LocalAlloc buffer.
            unsafe {
                std::slice::from_raw_parts_mut(self.0.pbData, self.0.cbData as usize).zeroize();
                let _ = LocalFree(Some(HLOCAL(self.0.pbData.cast())));
            }
        }
    }
}

pub(super) fn seal(input: &[u8]) -> Result<Zeroizing<Vec<u8>>> {
    transform(input, true).context("Не удалось защитить ключи учётной записью Windows")
}

pub(super) fn open(input: &[u8]) -> Result<Zeroizing<Vec<u8>>> {
    transform(input, false)
        .context("Не удалось открыть защищённые данные в этой учётной записи Windows")
}

fn transform(input: &[u8], protect: bool) -> Result<Zeroizing<Vec<u8>>> {
    let source = CRYPT_INTEGER_BLOB {
        cbData: u32::try_from(input.len())?,
        pbData: input.as_ptr().cast_mut(),
    };
    let mut output = WindowsBlob(CRYPT_INTEGER_BLOB::default());
    // DPAPI reads source for the duration of the call and owns allocation of output.
    unsafe {
        if protect {
            CryptProtectData(
                &source,
                PCWSTR::null(),
                None,
                None,
                None,
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output.0,
            )?;
        } else {
            CryptUnprotectData(
                &source,
                None,
                None,
                None,
                None,
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output.0,
            )?;
        }
    }
    ensure!(!output.0.pbData.is_null(), "Windows вернула пустой буфер");
    let bytes = unsafe { std::slice::from_raw_parts(output.0.pbData, output.0.cbData as usize) };
    Ok(Zeroizing::new(bytes.to_vec()))
}
