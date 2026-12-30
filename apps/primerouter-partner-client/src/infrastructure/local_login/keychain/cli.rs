use super::{
    ERR_SEC_ITEM_NOT_FOUND, ERR_SEC_NO_DEFAULT_KEYCHAIN, ERR_SEC_NO_SUCH_KEYCHAIN,
    SilentInteractionPolicy,
};
use crate::domain::local_login::{LocalLoginReadError, LocalLoginReadMode};
use core_foundation::{
    array::{CFArray, CFArrayRef},
    base::{CFType, CFTypeRef, TCFType},
    boolean::CFBoolean,
    dictionary::CFDictionary,
    string::{CFString, CFStringRef},
};
use security_framework_sys::{base::SecKeychainRef, item::*, keychain_item::SecItemCopyMatching};
use std::{
    io::Read,
    process::{Child, Command, Stdio},
    sync::mpsc,
    time::{Duration, Instant},
};

const MAX_BYTES: u64 = 2 * 1024 * 1024;

unsafe extern "C" {
    static kSecACLAuthorizationDecrypt: CFStringRef;
    fn SecKeychainItemCopyKeychain(item: CFTypeRef, keychain: *mut SecKeychainRef) -> i32;
    fn SecKeychainGetStatus(keychain: SecKeychainRef, status: *mut u32) -> i32;
    fn SecKeychainItemCopyAccess(item: CFTypeRef, access: *mut CFTypeRef) -> i32;
    fn SecAccessCopyMatchingACLList(access: CFTypeRef, authorization: CFTypeRef) -> CFArrayRef;
    fn SecACLCopyContents(
        acl: CFTypeRef,
        applications: *mut CFArrayRef,
        description: *mut CFStringRef,
        selector: *mut u16,
    ) -> i32;
    fn SecTrustedApplicationValidateWithPath(
        application: CFTypeRef,
        path: *const std::ffi::c_char,
    ) -> i32;
}

pub(super) fn read(
    service: &str,
    account: &str,
    mode: LocalLoginReadMode,
) -> Result<String, LocalLoginReadError> {
    if mode == LocalLoginReadMode::Silent {
        preflight(service, account)?;
    }
    let mut child = ChildGuard(
        Command::new("/usr/bin/security")
            .args(["find-generic-password", "-a", account, "-s", service, "-w"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|_| LocalLoginReadError::Unavailable)?,
    );
    let stdout = child
        .0
        .stdout
        .take()
        .ok_or(LocalLoginReadError::Unavailable)?;
    let stderr = child
        .0
        .stderr
        .take()
        .ok_or(LocalLoginReadError::Unavailable)?;
    let (sender, receiver) = mpsc::channel();
    for (stdout, stream) in [
        (true, Box::new(stdout) as Box<dyn Read + Send>),
        (false, Box::new(stderr) as Box<dyn Read + Send>),
    ] {
        let sender = sender.clone();
        std::thread::spawn(move || {
            let mut bytes = Vec::new();
            let result = stream
                .take(MAX_BYTES + 1)
                .read_to_end(&mut bytes)
                .map(|_| bytes);
            let _ = sender.send((stdout, result));
        });
    }
    drop(sender);
    let timeout = match mode {
        LocalLoginReadMode::Silent => Duration::from_secs(2),
        LocalLoginReadMode::Interactive => Duration::from_secs(110),
    };
    let deadline = Instant::now() + timeout;
    let mut output = None;
    let mut received = 0;
    let mut status = None;
    loop {
        while let Ok((stdout, result)) = receiver.try_recv() {
            let bytes = result.map_err(|_| LocalLoginReadError::Unavailable)?;
            if bytes.len() as u64 > MAX_BYTES {
                return Err(LocalLoginReadError::Invalid);
            }
            if stdout {
                output = Some(bytes);
            }
            received += 1;
        }
        if status.is_none() {
            status = child
                .0
                .try_wait()
                .map_err(|_| LocalLoginReadError::Unavailable)?;
        }
        if let Some(status) = status.filter(|_| received == 2) {
            return match status.code() {
                Some(0) => {
                    let mut value = String::from_utf8(output.ok_or(LocalLoginReadError::Invalid)?)
                        .map_err(|_| LocalLoginReadError::Invalid)?;
                    if value.ends_with('\n') {
                        value.pop();
                    }
                    Ok(value)
                }
                Some(44 | 50 | 37) => Err(LocalLoginReadError::Missing),
                Some(36 | 51 | 128) => Err(LocalLoginReadError::AuthorizationRequired),
                _ => Err(LocalLoginReadError::Unavailable),
            };
        }
        if Instant::now() >= deadline {
            return Err(LocalLoginReadError::AuthorizationRequired);
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

// Inspect metadata without reading the secret. This gates known interactive cases;
// Keychain state can still change between preflight and the separate Apple process.
fn preflight(service: &str, account: &str) -> Result<(), LocalLoginReadError> {
    let _policy = SilentInteractionPolicy::enter()?;
    let query = unsafe {
        CFDictionary::from_CFType_pairs(&[
            (
                CFString::wrap_under_get_rule(kSecClass),
                CFString::wrap_under_get_rule(kSecClassGenericPassword).into_CFType(),
            ),
            (
                CFString::wrap_under_get_rule(kSecAttrService),
                CFString::new(service).into_CFType(),
            ),
            (
                CFString::wrap_under_get_rule(kSecAttrAccount),
                CFString::new(account).into_CFType(),
            ),
            (
                CFString::wrap_under_get_rule(kSecReturnRef),
                CFBoolean::true_value().into_CFType(),
            ),
            (
                CFString::wrap_under_get_rule(kSecUseAuthenticationUI),
                CFString::wrap_under_get_rule(super::kSecUseAuthenticationUIFail).into_CFType(),
            ),
        ])
    };
    let mut item = std::ptr::null();
    let status = unsafe { SecItemCopyMatching(query.as_concrete_TypeRef(), &mut item) };
    if matches!(
        status,
        ERR_SEC_ITEM_NOT_FOUND | ERR_SEC_NO_SUCH_KEYCHAIN | ERR_SEC_NO_DEFAULT_KEYCHAIN
    ) {
        return Err(LocalLoginReadError::Missing);
    }
    if status != 0 || item.is_null() {
        return Err(LocalLoginReadError::AuthorizationRequired);
    }
    let item = unsafe { CFType::wrap_under_create_rule(item) };
    let mut keychain = std::ptr::null_mut();
    if unsafe { SecKeychainItemCopyKeychain(item.as_CFTypeRef(), &mut keychain) } != 0
        || keychain.is_null()
    {
        return Err(LocalLoginReadError::Unavailable);
    }
    let keychain = unsafe { CFType::wrap_under_create_rule(keychain.cast()) };
    let mut flags = 0;
    if unsafe { SecKeychainGetStatus(keychain.as_CFTypeRef().cast_mut().cast(), &mut flags) } != 0
        || flags & 1 == 0
    {
        return Err(LocalLoginReadError::AuthorizationRequired);
    }
    let mut access = std::ptr::null();
    if unsafe { SecKeychainItemCopyAccess(item.as_CFTypeRef(), &mut access) } != 0
        || access.is_null()
    {
        return Err(LocalLoginReadError::AuthorizationRequired);
    }
    let access = unsafe { CFType::wrap_under_create_rule(access) };
    let acls = unsafe {
        SecAccessCopyMatchingACLList(access.as_CFTypeRef(), kSecACLAuthorizationDecrypt.cast())
    };
    if acls.is_null() {
        return Err(LocalLoginReadError::AuthorizationRequired);
    }
    let acls = unsafe { CFArray::<CFType>::wrap_under_create_rule(acls) };
    for acl in acls.iter() {
        let mut applications = std::ptr::null();
        let mut description = std::ptr::null();
        let mut selector = 0;
        let status = unsafe {
            SecACLCopyContents(
                acl.as_CFTypeRef(),
                &mut applications,
                &mut description,
                &mut selector,
            )
        };
        let applications = (!applications.is_null())
            .then(|| unsafe { CFArray::<CFType>::wrap_under_create_rule(applications) });
        let _description = (!description.is_null())
            .then(|| unsafe { CFString::wrap_under_create_rule(description) });
        if status != 0 || selector != 0 {
            continue;
        }
        if applications.as_ref().is_none_or(|apps| {
            apps.iter().any(|app| unsafe {
                SecTrustedApplicationValidateWithPath(
                    app.as_CFTypeRef(),
                    c"/usr/bin/security".as_ptr(),
                ) == 0
            })
        }) {
            return Ok(());
        }
    }
    Err(LocalLoginReadError::AuthorizationRequired)
}

struct ChildGuard(Child);
impl Drop for ChildGuard {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
