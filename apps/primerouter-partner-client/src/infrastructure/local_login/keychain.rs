use crate::domain::local_login::{LocalLoginReadError, LocalLoginReadMode};
use core_foundation::{
    base::{CFType, TCFType},
    boolean::CFBoolean,
    data::CFData,
    dictionary::CFDictionary,
    string::{CFString, CFStringRef},
};
use security_framework::os::macos::keychain::SecKeychain;
use security_framework_sys::{
    item::*, keychain::SecKeychainSetUserInteractionAllowed, keychain_item::SecItemCopyMatching,
};
use std::sync::Mutex;

mod cli;

pub(super) const ERR_SEC_ITEM_NOT_FOUND: i32 = -25300;
pub(super) const ERR_SEC_NO_SUCH_KEYCHAIN: i32 = -25294;
pub(super) const ERR_SEC_NO_DEFAULT_KEYCHAIN: i32 = -25307;
const ERR_SEC_INTERACTION_NOT_ALLOWED: i32 = -25308;
const ERR_SEC_AUTH_FAILED: i32 = -25293;
const ERR_SEC_USER_CANCELED: i32 = -128;

static READ_GATE: Mutex<()> = Mutex::new(());

struct SilentInteractionPolicy {
    previous: bool,
}

impl SilentInteractionPolicy {
    fn enter() -> Result<Self, LocalLoginReadError> {
        let previous = SecKeychain::user_interaction_allowed()
            .map_err(|_| LocalLoginReadError::Unavailable)?;
        if unsafe { SecKeychainSetUserInteractionAllowed(0) } != 0 {
            return Err(LocalLoginReadError::Unavailable);
        }
        Ok(Self { previous })
    }
}

impl Drop for SilentInteractionPolicy {
    fn drop(&mut self) {
        unsafe {
            SecKeychainSetUserInteractionAllowed(u8::from(self.previous));
        }
    }
}

// The system constant is absent from security-framework-sys's bindings.
unsafe extern "C" {
    static kSecUseAuthenticationUIFail: CFStringRef;
}

pub(super) fn read(
    service: &str,
    account: &str,
    mode: LocalLoginReadMode,
) -> Result<String, LocalLoginReadError> {
    // Legacy Keychain ACL checks also need their process policy; every local
    // Keychain read shares this gate so interactive reads cannot overlap it.
    let _gate = READ_GATE
        .lock()
        .map_err(|_| LocalLoginReadError::Unavailable)?;
    if (service == "gemini" && account == "antigravity")
        || (service == "Claude Safe Storage" && account == "Claude Key")
        || service == "Claude Code-credentials"
        || service
            .strip_prefix("Claude Code-credentials-")
            .is_some_and(|suffix| {
                suffix.len() == 8 && suffix.bytes().all(|byte| byte.is_ascii_hexdigit())
            })
    {
        return cli::read(service, account, mode);
    }
    let _policy = match mode {
        LocalLoginReadMode::Silent => Some(SilentInteractionPolicy::enter()?),
        LocalLoginReadMode::Interactive => None,
    };
    let mut query = unsafe {
        vec![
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
                CFString::wrap_under_get_rule(kSecReturnData),
                CFBoolean::true_value().into_CFType(),
            ),
        ]
    };
    if mode == LocalLoginReadMode::Silent {
        query.push(unsafe {
            (
                CFString::wrap_under_get_rule(kSecUseAuthenticationUI),
                CFString::wrap_under_get_rule(kSecUseAuthenticationUIFail).into_CFType(),
            )
        });
    }
    let query = CFDictionary::from_CFType_pairs(&query);
    let mut result = std::ptr::null();
    let status = unsafe { SecItemCopyMatching(query.as_concrete_TypeRef(), &mut result) };
    if status != 0 {
        return Err(match status {
            ERR_SEC_ITEM_NOT_FOUND | ERR_SEC_NO_SUCH_KEYCHAIN | ERR_SEC_NO_DEFAULT_KEYCHAIN => {
                LocalLoginReadError::Missing
            }
            ERR_SEC_INTERACTION_NOT_ALLOWED | ERR_SEC_AUTH_FAILED | ERR_SEC_USER_CANCELED => {
                LocalLoginReadError::AuthorizationRequired
            }
            _ => LocalLoginReadError::Unavailable,
        });
    }
    if result.is_null() {
        return Err(LocalLoginReadError::Invalid);
    }
    let result = unsafe { CFType::wrap_under_create_rule(result) };
    let data = result
        .downcast::<CFData>()
        .ok_or(LocalLoginReadError::Invalid)?;
    if data.len() > 2 * 1024 * 1024 {
        return Err(LocalLoginReadError::Invalid);
    }
    String::from_utf8(data.bytes().to_vec()).map_err(|_| LocalLoginReadError::Invalid)
}
