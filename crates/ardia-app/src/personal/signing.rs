use std::path::Path;

pub fn running_code_matches(pin: &str) -> bool {
    mac::running_code_matches(pin)
}

pub fn signed_like_this_app(bundle: &Path) -> bool {
    mac::signed_like_this_app(bundle)
}

mod mac {
    use std::ffi::c_void;
    use std::path::Path;

    use objc2::msg_send;
    use objc2::rc::Retained;
    use objc2::runtime::AnyObject;
    use objc2_foundation::{NSArray, NSData, NSNumber, NSString, NSURL};
    use sha1::Digest as _;

    use crate::personal::BUNDLE_ID;

    type OSStatus = i32;
    type CFTypeRef = *const c_void;

    const DEFAULT_FLAGS: u32 = 0;
    const SIGNING_INFORMATION: u32 = 1 << 1;
    const ADHOC: u32 = 0x2;
    const CHECK_ALL_ARCHITECTURES: u32 = 1 << 0;
    const CHECK_NESTED_CODE: u32 = 1 << 3;
    const STRICT_VALIDATE: u32 = 1 << 4;
    const WHOLE_BUNDLE: u32 = STRICT_VALIDATE | CHECK_ALL_ARCHITECTURES | CHECK_NESTED_CODE;
    const STAGED_BUNDLE: u32 = CHECK_NESTED_CODE | CHECK_ALL_ARCHITECTURES;

    #[link(name = "Security", kind = "framework")]
    unsafe extern "C" {
        static kSecCodeInfoIdentifier: CFTypeRef;
        static kSecCodeInfoFlags: CFTypeRef;
        static kSecCodeInfoCertificates: CFTypeRef;
        fn SecCodeCopySelf(flags: u32, code: *mut CFTypeRef) -> OSStatus;
        fn SecCodeCopyStaticCode(code: CFTypeRef, flags: u32, out: *mut CFTypeRef) -> OSStatus;
        fn SecStaticCodeCreateWithPath(
            path: CFTypeRef,
            flags: u32,
            out: *mut CFTypeRef,
        ) -> OSStatus;
        fn SecCodeCopySigningInformation(
            code: CFTypeRef,
            flags: u32,
            information: *mut CFTypeRef,
        ) -> OSStatus;
        fn SecCertificateCopyData(certificate: CFTypeRef) -> CFTypeRef;
        fn SecCertificateGetTypeID() -> usize;
        fn SecRequirementCreateWithString(
            text: CFTypeRef,
            flags: u32,
            requirement: *mut CFTypeRef,
        ) -> OSStatus;
        fn SecCodeCopyDesignatedRequirement(
            code: CFTypeRef,
            flags: u32,
            requirement: *mut CFTypeRef,
        ) -> OSStatus;
        fn SecCodeCheckValidity(code: CFTypeRef, flags: u32, requirement: CFTypeRef) -> OSStatus;
        fn SecStaticCodeCheckValidity(
            code: CFTypeRef,
            flags: u32,
            requirement: CFTypeRef,
        ) -> OSStatus;
    }

    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        fn CFRelease(object: CFTypeRef);
        fn CFGetTypeID(object: CFTypeRef) -> usize;
    }

    struct Owned(CFTypeRef);

    impl Drop for Owned {
        fn drop(&mut self) {
            unsafe { CFRelease(self.0) };
        }
    }

    fn copied(make: impl FnOnce(*mut CFTypeRef) -> OSStatus) -> Option<Owned> {
        let mut object: CFTypeRef = std::ptr::null();
        let status = make(&mut object);
        let object = (!object.is_null()).then(|| Owned(object))?;
        (status == 0).then_some(object)
    }

    fn running_code() -> Option<Owned> {
        copied(|out| unsafe { SecCodeCopySelf(DEFAULT_FLAGS, out) })
    }

    fn static_code(running: &Owned) -> Option<Owned> {
        copied(|out| unsafe { SecCodeCopyStaticCode(running.0, DEFAULT_FLAGS, out) })
    }

    fn code_at(path: &Path) -> Option<Owned> {
        let url = NSURL::fileURLWithPath(&NSString::from_str(path.to_str()?));
        copied(|out| unsafe {
            SecStaticCodeCreateWithPath(Retained::as_ptr(&url).cast(), DEFAULT_FLAGS, out)
        })
    }

    fn designated(code: &Owned) -> Option<Owned> {
        copied(|out| unsafe { SecCodeCopyDesignatedRequirement(code.0, DEFAULT_FLAGS, out) })
    }

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|b| format!("{b:02x}")).collect()
    }

    fn value(dictionary: &AnyObject, key: CFTypeRef) -> Option<&AnyObject> {
        unsafe {
            let found: *mut AnyObject =
                msg_send![dictionary, objectForKey: key as *const AnyObject];
            found.as_ref()
        }
    }

    fn leaf_certificate(information: &AnyObject) -> Option<Vec<u8>> {
        let leaf = value(information, unsafe { kSecCodeInfoCertificates })?
            .downcast_ref::<NSArray>()?
            .firstObject()?;
        let leaf = Retained::as_ptr(&leaf) as CFTypeRef;
        if unsafe { CFGetTypeID(leaf) != SecCertificateGetTypeID() } {
            return None;
        }
        let data = unsafe { SecCertificateCopyData(leaf) };
        let data = (!data.is_null()).then(|| Owned(data))?;
        let bytes = unsafe { &*(data.0 as *const NSData) }.to_vec();
        (!bytes.is_empty()).then_some(bytes)
    }

    fn signing_facts(code: &Owned) -> Option<(String, u32, Vec<u8>)> {
        let information = copied(|out| unsafe {
            SecCodeCopySigningInformation(code.0, SIGNING_INFORMATION, out)
        })?;
        let found = unsafe { (information.0 as *const AnyObject).as_ref() }?;
        let identifier = value(found, unsafe { kSecCodeInfoIdentifier })?
            .downcast_ref::<NSString>()?
            .to_string();
        let flags = value(found, unsafe { kSecCodeInfoFlags })?
            .downcast_ref::<NSNumber>()?
            .as_u32();
        Some((identifier, flags, leaf_certificate(found)?))
    }

    fn pinned_requirement(code: &Owned, identifier: &str, pin: &str) -> Option<Owned> {
        let (signed_as, flags, certificate) = signing_facts(code)?;
        if signed_as != identifier || flags & ADHOC != 0 {
            return None;
        }
        if hex(&sha2::Sha256::digest(&certificate)) != pin {
            return None;
        }
        let text = NSString::from_str(&format!(
            "identifier \"{identifier}\" and certificate leaf = H\"{}\"",
            hex(&sha1::Sha1::digest(&certificate))
        ));
        copied(|out| unsafe {
            SecRequirementCreateWithString(Retained::as_ptr(&text).cast(), DEFAULT_FLAGS, out)
        })
    }

    fn static_code_matches(code: &Owned, identifier: &str, pin: &str) -> bool {
        let Some(pinned) = pinned_requirement(code, identifier, pin) else {
            return false;
        };
        let valid = |requirement: &Owned| unsafe {
            SecStaticCodeCheckValidity(code.0, WHOLE_BUNDLE, requirement.0) == 0
        };
        valid(&pinned) && designated(code).is_some_and(|requirement| valid(&requirement))
    }

    pub fn running_code_matches(pin: &str) -> bool {
        let Some(running) = running_code() else {
            return false;
        };
        let Some(code) = static_code(&running) else {
            return false;
        };
        let Some(pinned) = pinned_requirement(&code, BUNDLE_ID, pin) else {
            return false;
        };
        static_code_matches(&code, BUNDLE_ID, pin)
            && unsafe { SecCodeCheckValidity(running.0, DEFAULT_FLAGS, pinned.0) == 0 }
    }

    #[cfg(test)]
    pub fn bundle_matches(bundle: &Path, identifier: &str, pin: &str) -> bool {
        code_at(bundle).is_some_and(|code| static_code_matches(&code, identifier, pin))
    }

    #[cfg(test)]
    pub fn leaf_pin(bundle: &Path) -> Option<String> {
        let (_, _, certificate) = signing_facts(&code_at(bundle)?)?;
        Some(hex(&sha2::Sha256::digest(&certificate)))
    }

    pub fn signed_like_this_app(bundle: &Path) -> bool {
        let own = running_code()
            .and_then(|running| static_code(&running))
            .and_then(|code| designated(&code));
        let (Some(own), Some(code)) = (own, code_at(bundle)) else {
            return false;
        };
        unsafe { SecStaticCodeCheckValidity(code.0, STAGED_BUNDLE, own.0) == 0 }
    }
}

#[cfg(test)]
mod tests {
    use super::mac::{bundle_matches, leaf_pin};
    use super::*;
    use crate::personal::BUNDLE_ID;

    const NOBODY: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    const SIGNED: &str = "/System/Applications/Calculator.app";
    const SIGNED_AS: &str = "com.apple.calculator";

    #[test]
    fn signed_code_matches_only_its_own_identifier_and_leaf_certificate() {
        let signed = Path::new(SIGNED);
        let pin = leaf_pin(signed).expect("a leaf certificate");
        assert_eq!(pin.len(), 64);
        assert!(bundle_matches(signed, SIGNED_AS, &pin));
        assert!(!bundle_matches(signed, SIGNED_AS, NOBODY));
        assert!(!bundle_matches(signed, BUNDLE_ID, &pin));
        assert!(!bundle_matches(Path::new("/nonexistent"), SIGNED_AS, &pin));
    }

    #[test]
    fn an_unpinned_test_runner_never_matches() {
        assert!(!running_code_matches(NOBODY));
        assert!(!signed_like_this_app(Path::new(SIGNED)));
        assert!(!signed_like_this_app(Path::new("/nonexistent")));
    }
}
