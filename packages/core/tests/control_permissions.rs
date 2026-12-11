#![cfg(windows)]

use moviepilot_core::{
    control::{self, Client, RuntimeLease},
    vault::Vault,
    AppError, Engine, Result,
};
use serde_json::json;
use std::{
    collections::HashMap,
    ffi::c_void,
    os::windows::ffi::OsStrExt,
    path::Path,
    ptr,
    sync::{Arc, Mutex},
};
use windows_sys::Win32::{
    Foundation::LocalFree,
    Security::{
        AclSizeInformation,
        Authorization::{ConvertStringSidToSidW, GetNamedSecurityInfoW, SE_FILE_OBJECT},
        EqualSid, GetAce, GetAclInformation, GetSecurityDescriptorControl, IsValidSid,
        MapGenericMask, ACCESS_ALLOWED_ACE, ACL_SIZE_INFORMATION, DACL_SECURITY_INFORMATION,
        GENERIC_MAPPING, OWNER_SECURITY_INFORMATION, SE_DACL_PRESENT, SE_DACL_PROTECTED,
    },
    Storage::FileSystem::{
        FILE_ALL_ACCESS, FILE_GENERIC_EXECUTE, FILE_GENERIC_READ, FILE_GENERIC_WRITE,
    },
};

#[derive(Default)]
struct MemoryVault(Mutex<HashMap<String, String>>);

impl Vault for MemoryVault {
    fn get(&self, key: &str) -> Result<String> {
        self.0
            .lock()
            .unwrap()
            .get(key)
            .cloned()
            .ok_or_else(|| AppError::new("credentials", "Missing fixture credential"))
    }

    fn set(&self, key: &str, value: &str) -> Result<()> {
        let mut values = self.0.lock().unwrap();
        if value.is_empty() {
            values.remove(key);
        } else {
            values.insert(key.to_owned(), value.to_owned());
        }
        Ok(())
    }
}

struct LocalAllocation(*mut c_void);

impl Drop for LocalAllocation {
    fn drop(&mut self) {
        // Both security APIs below allocate their successful outputs with LocalAlloc.
        unsafe {
            LocalFree(self.0);
        }
    }
}

fn assert_owner_only_dacl(path: &Path) {
    let path: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    let mut descriptor = ptr::null_mut();
    let mut owner = ptr::null_mut();
    let mut dacl = ptr::null_mut();
    // All returned pointers remain owned by the descriptor allocation below.
    let result = unsafe {
        GetNamedSecurityInfoW(
            path.as_ptr(),
            SE_FILE_OBJECT,
            OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION,
            &mut owner,
            ptr::null_mut(),
            &mut dacl,
            ptr::null_mut(),
            &mut descriptor,
        )
    };
    assert_eq!(result, 0, "GetNamedSecurityInfoW failed: {result}");
    let _descriptor = LocalAllocation(descriptor);
    assert!(!descriptor.is_null());
    assert!(!owner.is_null());
    assert!(!dacl.is_null(), "A null DACL would grant everyone access");
    assert_ne!(unsafe { IsValidSid(owner) }, 0);

    let mut control = 0;
    let mut revision = 0;
    assert_ne!(
        unsafe { GetSecurityDescriptorControl(descriptor, &mut control, &mut revision) },
        0
    );
    assert_ne!(control & SE_DACL_PRESENT, 0);
    assert_ne!(
        control & SE_DACL_PROTECTED,
        0,
        "Parent ACEs must not be inherited"
    );

    let mut information = ACL_SIZE_INFORMATION::default();
    assert_ne!(
        unsafe {
            GetAclInformation(
                dacl,
                ptr::from_mut(&mut information).cast(),
                std::mem::size_of::<ACL_SIZE_INFORMATION>() as u32,
                AclSizeInformation,
            )
        },
        0
    );
    assert_eq!(
        information.AceCount, 1,
        "Only the Owner Rights ACE is permitted"
    );
    let mut ace = ptr::null_mut();
    assert_ne!(unsafe { GetAce(dacl, 0, &mut ace) }, 0);
    assert!(!ace.is_null());
    // GetAce returns a valid ACE within the still-live security descriptor.
    let ace = unsafe { &*ace.cast::<ACCESS_ALLOWED_ACE>() };
    assert_eq!(ace.Header.AceType, 0, "Expected ACCESS_ALLOWED_ACE_TYPE");
    assert_eq!(
        ace.Header.AceFlags, 0,
        "No inherited or inheritable ACEs are permitted"
    );

    let mapping = GENERIC_MAPPING {
        GenericRead: FILE_GENERIC_READ,
        GenericWrite: FILE_GENERIC_WRITE,
        GenericExecute: FILE_GENERIC_EXECUTE,
        GenericAll: FILE_ALL_ACCESS,
    };
    let mut mask = ace.Mask;
    // Windows may persist GA as its file-specific FA equivalent.
    unsafe { MapGenericMask(&mut mask, &mapping) };
    assert_eq!(
        mask, FILE_ALL_ACCESS,
        "Owner Rights must receive generic all access"
    );

    // S-1-3-4 is the Owner Rights SID (OW in D:P(A;;GA;;;OW)).
    let expected_sid: Vec<u16> = "S-1-3-4\0".encode_utf16().collect();
    let mut owner_rights = ptr::null_mut();
    assert_ne!(
        unsafe { ConvertStringSidToSidW(expected_sid.as_ptr(), &mut owner_rights) },
        0
    );
    let _owner_rights = LocalAllocation(owner_rights);
    let actual_sid = ptr::addr_of!(ace.SidStart).cast_mut().cast();
    assert_ne!(
        unsafe { EqualSid(actual_sid, owner_rights) },
        0,
        "The only trustee must be Owner Rights"
    );
}

#[tokio::test]
async fn windows_discovery_has_a_protected_owner_only_dacl_and_remains_usable() {
    let root = tempfile::tempdir().unwrap();
    let lease = RuntimeLease::acquire(root.path()).unwrap();
    let engine = Engine::with_vault(lease.profile(), Arc::new(MemoryVault::default())).unwrap();
    let server = control::start(engine.clone(), &lease).await.unwrap();
    let discovery = root.path().join("run/control.json");

    assert_owner_only_dacl(&discovery);
    let client = Client::connect(root.path()).unwrap();
    assert_eq!(
        client
            .execute(&json!({"type":"get_settings"}))
            .await
            .unwrap(),
        serde_json::to_value(engine.settings().unwrap()).unwrap()
    );
    server.shutdown().await;
    assert!(
        !discovery.exists(),
        "Shutdown must remove the runtime credential"
    );
    assert_eq!(
        Client::connect(root.path()).err().unwrap().code,
        "engine_unavailable"
    );
}
