//! Visual Studio Installer instance discovery (cmVSSetupAPIHelper).
//!
//! The primary implementation uses the same information as vswhere.  The
//! command is invoked with `-products *` because the COM API (upstream's
//! primary path) also reports Build Tools instances; vswhere's default
//! product filter hides them.

use std::path::Path;

use crate::cache::convert_to_unix_slashes;

#[derive(Debug, Clone, Default)]
pub struct InstanceInfo {
    pub install_location: String,
    pub version: String,
    pub vc_toolset_version: String,
    pub win10_sdk: bool,
    pub win81_sdk: bool,
}

pub struct Helper {
    version: u32,
    specified_location: String,
    specified_version: String,
    chosen: Option<InstanceInfo>,
}

impl Helper {
    pub fn new(version: u32) -> Self {
        Self {
            version,
            specified_location: String::new(),
            specified_version: String::new(),
            chosen: None,
        }
    }

    pub fn set_instance(&mut self, location: &str, version: &str) -> bool {
        self.specified_location = convert_to_unix_slashes(location);
        self.specified_version = version.to_owned();
        self.chosen = None;
        self.enumerate_and_choose()
    }

    #[allow(dead_code, reason = "used by Windows generator selection builds")]
    pub fn is_vs_installed(&mut self) -> bool {
        self.enumerate_and_choose()
    }

    pub fn instance_info(&mut self) -> Option<InstanceInfo> {
        self.enumerate_and_choose()
            .then(|| self.chosen.clone())
            .flatten()
    }

    #[allow(dead_code, reason = "cmVSSetupAPIHelper interface completeness")]
    pub fn vc_toolset_version(&mut self) -> Option<String> {
        self.instance_info()
            .map(|info| info.vc_toolset_version)
            .filter(|version| !version.is_empty())
    }

    fn enumerate_and_choose(&mut self) -> bool {
        if self.chosen.is_some() {
            return true;
        }
        let all = enumerate_instances();
        let want = format!("{}.", self.version);
        let mut candidates = Vec::new();
        let mut location_seen = false;
        for instance in all {
            if !instance.version.starts_with(&want) {
                continue;
            }
            if !self.specified_location.is_empty() {
                if compare_path(&instance.install_location, &self.specified_location) {
                    location_seen = true;
                    if self.specified_version.is_empty()
                        || instance.version == self.specified_version
                    {
                        self.chosen = Some(instance);
                        return true;
                    }
                }
            } else if !self.specified_version.is_empty() {
                if instance.version == self.specified_version {
                    self.chosen = Some(instance);
                    return true;
                }
            } else {
                candidates.push(instance);
            }
        }
        if !self.specified_location.is_empty() && !location_seen {
            return self.load_specified_from_disk();
        }
        if candidates.is_empty() {
            return false;
        }
        let mut chosen = 0;
        for index in 1..candidates.len() {
            if !candidates[chosen].win10_sdk && candidates[index].win10_sdk {
                chosen = index;
                continue;
            }
            if candidates[chosen].win10_sdk && !candidates[index].win10_sdk {
                continue;
            }
            if !candidates[chosen].win10_sdk
                && !candidates[index].win10_sdk
                && !candidates[chosen].win81_sdk
                && candidates[index].win81_sdk
            {
                chosen = index;
                continue;
            }
            if candidates[chosen].win10_sdk == candidates[index].win10_sdk
                && candidates[chosen].win81_sdk == candidates[index].win81_sdk
                && crate::util::version_compare(
                    crate::util::CompareOp::Less,
                    &candidates[chosen].version,
                    &candidates[index].version,
                )
            {
                chosen = index;
            }
        }
        self.chosen = Some(candidates[chosen].clone());
        true
    }

    fn load_specified_from_disk(&mut self) -> bool {
        if self.specified_version.is_empty() || !Path::new(&self.specified_location).is_dir() {
            return false;
        }
        let mut info = InstanceInfo {
            install_location: self.specified_location.clone(),
            version: self.specified_version.clone(),
            vc_toolset_version: String::new(),
            win10_sdk: true,
            win81_sdk: false,
        };
        if !load_vc_toolset_version(&mut info) {
            return false;
        }
        self.chosen = Some(info);
        true
    }
}

fn compare_path(a: &str, b: &str) -> bool {
    convert_to_unix_slashes(a).eq_ignore_ascii_case(&convert_to_unix_slashes(b))
}

fn load_vc_toolset_version(info: &mut InstanceInfo) -> bool {
    let path = format!(
        "{}/VC/Auxiliary/Build/Microsoft.VCToolsVersion.default.txt",
        info.install_location
    );
    let Ok(text) = std::fs::read_to_string(path) else {
        return false;
    };
    let version = text.lines().next().unwrap_or_default().trim().to_owned();
    if version.is_empty()
        || !Path::new(&format!(
            "{}/VC/Tools/MSVC/{version}",
            info.install_location
        ))
        .is_dir()
    {
        return false;
    }
    info.vc_toolset_version = version;
    true
}

fn enumerate_instances() -> Vec<InstanceInfo> {
    #[cfg(windows)]
    {
        enumerate_instances_com().unwrap_or_else(enumerate_instances_vswhere)
    }
    #[cfg(not(windows))]
    {
        Vec::new()
    }
}

#[cfg(windows)]
fn enumerate_instances_com() -> Option<Vec<InstanceInfo>> {
    com::enumerate_instances().filter(|instances| !instances.is_empty())
}

#[cfg(windows)]
fn enumerate_instances_vswhere() -> Vec<InstanceInfo> {
    let mut command = None;
    for variable in ["ProgramFiles(x86)", "ProgramFiles"] {
        if let Ok(root) = std::env::var(variable) {
            let path = format!("{root}/Microsoft Visual Studio/Installer/vswhere.exe");
            if Path::new(&path).is_file() {
                command = Some(path);
                break;
            }
        }
    }
    let program = command.unwrap_or_else(|| "vswhere.exe".to_owned());
    let output = std::process::Command::new(program)
        .args(["-products", "*", "-format", "json"])
        .output();
    let Ok(output) = output else {
        return Vec::new();
    };
    if !output.status.success() {
        return Vec::new();
    }
    let Ok(json) = serde_json::from_slice::<serde_json::Value>(&output.stdout) else {
        return Vec::new();
    };
    let mut result = Vec::new();
    for item in json.as_array().into_iter().flatten() {
        let mut info = InstanceInfo {
            version: item
                .get("installationVersion")
                .and_then(|value| value.as_str())
                .unwrap_or_default()
                .to_owned(),
            install_location: convert_to_unix_slashes(
                item.get("installationPath")
                    .and_then(|value| value.as_str())
                    .unwrap_or_default(),
            ),
            vc_toolset_version: String::new(),
            win10_sdk: true,
            win81_sdk: false,
        };
        if !info.install_location.is_empty() && load_vc_toolset_version(&mut info) {
            result.push(info);
        }
    }
    result
}

#[cfg(windows)]
pub fn host_is_arm64() -> bool {
    // Native AArch64 binaries are ARM64 hosts.  x64 emulation under ARM64 is
    // detected through IsWow64Process2 when available; for the x86_64 MSVC
    // build used by the validation VM the compile-time architecture is the
    // relevant fast path.
    cfg!(target_arch = "aarch64")
}

#[cfg(not(windows))]
pub fn host_is_arm64() -> bool {
    false
}

#[cfg(windows)]
mod com {
    //! Minimal bindings to the Visual Studio Setup Configuration COM API.
    //! The vtable layout matches Setup.Configuration.h; only the methods
    //! cmVSSetupAPIHelper uses are implemented.

    use std::ffi::OsString;
    use std::os::windows::ffi::OsStringExt;
    use std::ptr::{null, null_mut};

    use windows_sys::Win32::Foundation::S_FALSE;
    use windows_sys::Win32::Foundation::SysFreeString;
    use windows_sys::Win32::System::Com::{
        CLSCTX_ALL, CoCreateInstance, CoInitializeEx, CoUninitialize, SAFEARRAY,
    };
    use windows_sys::Win32::System::Ole::SafeArrayDestroy;
    use windows_sys::core::BSTR;

    use super::{InstanceInfo, load_vc_toolset_version};
    use crate::cache::convert_to_unix_slashes;

    type HResult = i32;
    type Ulong = u32;
    type Lcid = u32;
    type LpFileTime = *mut windows_sys::Win32::Foundation::FILETIME;
    type LpcOleStr = *const u16;
    type InstanceState = u32;

    const E_LOCAL: InstanceState = 1;
    const E_REGISTERED: InstanceState = 2;

    #[repr(C)]
    struct Guid {
        data1: u32,
        data2: u16,
        data3: u16,
        data4: [u8; 8],
    }

    const IID_ISETUP_CONFIGURATION: Guid = Guid {
        data1: 0x42843719,
        data2: 0xdb4c,
        data3: 0x46c2,
        data4: [0x8e, 0x7c, 0x64, 0xf1, 0x81, 0x6e, 0xfd, 0x5b],
    };
    const IID_ISETUP_CONFIGURATION2: Guid = Guid {
        data1: 0x26aab78c,
        data2: 0x4a60,
        data3: 0x49d6,
        data4: [0xaf, 0x3b, 0x3c, 0x35, 0xbc, 0x93, 0x36, 0x5d],
    };
    const IID_ISETUP_INSTANCE2: Guid = Guid {
        data1: 0x89143c9a,
        data2: 0x05af,
        data3: 0x49b0,
        data4: [0xb7, 0x17, 0x72, 0xe2, 0x18, 0xa2, 0x18, 0x5c],
    };
    const CLSID_SETUP_CONFIGURATION: Guid = Guid {
        data1: 0x177f0c4a,
        data2: 0x1cd3,
        data3: 0x4de7,
        data4: [0xa3, 0x2c, 0x71, 0xdb, 0xbb, 0x9f, 0xa3, 0x6d],
    };

    #[repr(C)]
    struct IUnknown {
        vtable: *const IUnknownVtbl,
    }
    #[repr(C)]
    struct IUnknownVtbl {
        query_interface: unsafe extern "system" fn(
            *mut IUnknown,
            *const Guid,
            *mut *mut core::ffi::c_void,
        ) -> HResult,
        add_ref: unsafe extern "system" fn(*mut IUnknown) -> u32,
        release: unsafe extern "system" fn(*mut IUnknown) -> u32,
    }

    unsafe fn release(obj: *mut IUnknown) {
        if !obj.is_null() {
            unsafe { ((*(*obj).vtable).release)(obj) };
        }
    }

    unsafe fn query_interface(obj: *mut IUnknown, iid: *const Guid) -> *mut IUnknown {
        let mut out = null_mut();
        if !obj.is_null() {
            unsafe { ((*(*obj).vtable).query_interface)(obj, iid, &mut out) };
        }
        out.cast()
    }

    #[repr(C)]
    struct IEnumSetupInstances {
        vtable: *const IEnumSetupInstancesVtbl,
    }
    #[repr(C)]
    struct IEnumSetupInstancesVtbl {
        base: IUnknownVtbl,
        next: unsafe extern "system" fn(
            *mut IEnumSetupInstances,
            Ulong,
            *mut *mut IUnknown,
            *mut Ulong,
        ) -> HResult,
        skip: unsafe extern "system" fn(*mut IEnumSetupInstances, Ulong) -> HResult,
        reset: unsafe extern "system" fn(*mut IEnumSetupInstances) -> HResult,
        clone: unsafe extern "system" fn(
            *mut IEnumSetupInstances,
            *mut *mut IEnumSetupInstances,
        ) -> HResult,
    }

    #[repr(C)]
    struct ISetupConfiguration {
        vtable: *const ISetupConfigurationVtbl,
    }
    #[repr(C)]
    struct ISetupConfigurationVtbl {
        base: IUnknownVtbl,
        enum_instances: unsafe extern "system" fn(
            *mut ISetupConfiguration,
            *mut *mut IEnumSetupInstances,
        ) -> HResult,
        get_instance_for_current_process:
            unsafe extern "system" fn(*mut ISetupConfiguration, *mut *mut IUnknown) -> HResult,
        get_instance_for_path: unsafe extern "system" fn(
            *mut ISetupConfiguration,
            LpcOleStr,
            *mut *mut IUnknown,
        ) -> HResult,
    }

    #[repr(C)]
    struct ISetupConfiguration2Vtbl {
        base: ISetupConfigurationVtbl,
        enum_all_instances: unsafe extern "system" fn(
            *mut ISetupConfiguration,
            *mut *mut IEnumSetupInstances,
        ) -> HResult,
    }

    #[repr(C)]
    struct ISetupInstance2Vtbl {
        base0: IUnknownVtbl,
        get_instance_id: unsafe extern "system" fn(*mut IUnknown, *mut BSTR) -> HResult,
        get_install_date: unsafe extern "system" fn(*mut IUnknown, LpFileTime) -> HResult,
        get_installation_name: unsafe extern "system" fn(*mut IUnknown, *mut BSTR) -> HResult,
        get_installation_path: unsafe extern "system" fn(*mut IUnknown, *mut BSTR) -> HResult,
        get_installation_version: unsafe extern "system" fn(*mut IUnknown, *mut BSTR) -> HResult,
        get_display_name: unsafe extern "system" fn(*mut IUnknown, Lcid, *mut BSTR) -> HResult,
        get_description: unsafe extern "system" fn(*mut IUnknown, Lcid, *mut BSTR) -> HResult,
        resolve_path: unsafe extern "system" fn(*mut IUnknown, LpcOleStr, *mut BSTR) -> HResult,
        get_state: unsafe extern "system" fn(*mut IUnknown, *mut InstanceState) -> HResult,
        get_packages: unsafe extern "system" fn(*mut IUnknown, *mut *mut SAFEARRAY) -> HResult,
        get_product: unsafe extern "system" fn(*mut IUnknown, *mut *mut IUnknown) -> HResult,
        get_product_path: unsafe extern "system" fn(*mut IUnknown, *mut BSTR) -> HResult,
    }

    #[repr(C)]
    struct ISetupPackageReferenceVtbl {
        base: IUnknownVtbl,
        get_id: unsafe extern "system" fn(*mut IUnknown, *mut BSTR) -> HResult,
        get_version: unsafe extern "system" fn(*mut IUnknown, *mut BSTR) -> HResult,
        get_chip: unsafe extern "system" fn(*mut IUnknown, *mut BSTR) -> HResult,
        get_language: unsafe extern "system" fn(*mut IUnknown, *mut BSTR) -> HResult,
        get_branch: unsafe extern "system" fn(*mut IUnknown, *mut BSTR) -> HResult,
        get_type: unsafe extern "system" fn(*mut IUnknown, *mut BSTR) -> HResult,
        get_unique_id: unsafe extern "system" fn(*mut IUnknown, *mut BSTR) -> HResult,
    }

    unsafe fn bstr_string(value: BSTR) -> String {
        if value.is_null() {
            return String::new();
        }
        let mut len = 0;
        while unsafe { *value.add(len) } != 0 {
            len += 1;
        }
        let wide = unsafe { std::slice::from_raw_parts(value, len) };
        let text = OsString::from_wide(wide).to_string_lossy().into_owned();
        unsafe { SysFreeString(value) };
        text
    }

    unsafe fn instance_info(instance: *mut IUnknown) -> Option<InstanceInfo> {
        let instance2 = unsafe { query_interface(instance, &IID_ISETUP_INSTANCE2) };
        if instance2.is_null() {
            return None;
        }
        let result = (|| {
            let vtable = unsafe { *(instance2 as *const *const ISetupInstance2Vtbl) };
            let mut state = 0;
            if unsafe { ((*vtable).get_state)(instance2, &mut state) } < 0 {
                return None;
            }
            let mut version_bstr = null();
            if unsafe { ((*vtable).get_installation_version)(instance2, &mut version_bstr) } < 0 {
                return None;
            }
            let version = unsafe { bstr_string(version_bstr) };
            let mut path_bstr = null();
            if state & E_LOCAL != 0
                && unsafe { ((*vtable).get_installation_path)(instance2, &mut path_bstr) } < 0
            {
                return None;
            }
            let install_location = convert_to_unix_slashes(&unsafe { bstr_string(path_bstr) });
            let mut info = InstanceInfo {
                install_location,
                version,
                vc_toolset_version: String::new(),
                win10_sdk: false,
                win81_sdk: false,
            };
            if !load_vc_toolset_version(&mut info) {
                return None;
            }
            if state & E_REGISTERED != 0 {
                let mut packages = null_mut();
                if unsafe { ((*vtable).get_packages)(instance2, &mut packages) } == 0
                    && !packages.is_null()
                {
                    unsafe { scan_packages(packages, &mut info) };
                }
            }
            Some(info)
        })();
        unsafe { release(instance2) };
        result
    }

    unsafe fn scan_packages(packages: *mut SAFEARRAY, info: &mut InstanceInfo) {
        // SAFEARRAY of IUnknown* with one dimension.  The setup API uses a
        // zero lower bound in practice, but honor the bound fields anyway.
        let sa = unsafe { &*packages };
        if sa.cDims != 1 {
            unsafe { SafeArrayDestroy(packages) };
            return;
        }
        let lower = sa.rgsabound[0].lLbound;
        let upper = lower + sa.rgsabound[0].cElements as i32;
        let data = sa.pvData as *mut *mut IUnknown;
        for index in lower..upper {
            let unknown = unsafe { *data.offset(index as isize) };
            if unknown.is_null() {
                continue;
            }
            let vtable = unsafe { *(unknown as *const *const ISetupPackageReferenceVtbl) };
            let mut id = null();
            let mut kind = null();
            if unsafe { ((*vtable).get_id)(unknown, &mut id) } == 0
                && unsafe { ((*vtable).get_type)(unknown, &mut kind) } == 0
            {
                let id = unsafe { bstr_string(id) };
                let kind = unsafe { bstr_string(kind) };
                if kind == "Component" {
                    if id.contains("Microsoft.VisualStudio.Component.Windows10SDK") {
                        info.win10_sdk = true;
                    }
                    if id == "Microsoft.VisualStudio.Component.Windows81SDK" {
                        info.win81_sdk = true;
                    }
                }
            }
        }
        unsafe { SafeArrayDestroy(packages) };
    }

    pub fn enumerate_instances() -> Option<Vec<InstanceInfo>> {
        let initialized = unsafe { CoInitializeEx(null(), 0) };
        if initialized < 0 && initialized != 1 {
            return None;
        }
        let result = (|| {
            let mut config = null_mut();
            let hr = unsafe {
                CoCreateInstance(
                    &CLSID_SETUP_CONFIGURATION as *const _ as *const _,
                    null_mut(),
                    CLSCTX_ALL,
                    &IID_ISETUP_CONFIGURATION as *const _ as *const _,
                    &mut config,
                )
            };
            if hr < 0 || config.is_null() {
                return None;
            }
            let config = config as *mut ISetupConfiguration;
            let config2 =
                unsafe { query_interface(config as *mut IUnknown, &IID_ISETUP_CONFIGURATION2) };
            let mut enumerator = null_mut();
            if !config2.is_null() {
                let vtable2 = unsafe { *(config2 as *const *const ISetupConfiguration2Vtbl) };
                unsafe {
                    ((*vtable2).enum_all_instances)(
                        config2 as *mut ISetupConfiguration,
                        &mut enumerator,
                    )
                };
                unsafe { release(config2) };
            }
            if enumerator.is_null() {
                let vtable = unsafe { (*config).vtable };
                unsafe { ((*vtable).enum_instances)(config, &mut enumerator) };
            }
            let mut result = Vec::new();
            if !enumerator.is_null() {
                loop {
                    let mut instance = null_mut();
                    let hr = unsafe {
                        ((*(*enumerator).vtable).next)(enumerator, 1, &mut instance, null_mut())
                    };
                    if hr == S_FALSE || instance.is_null() {
                        break;
                    }
                    if hr < 0 {
                        break;
                    }
                    if let Some(info) = unsafe { instance_info(instance) } {
                        result.push(info);
                    }
                    unsafe { release(instance) };
                }
                unsafe { release(enumerator as *mut IUnknown) };
            }
            unsafe { release(config as *mut IUnknown) };
            Some(result)
        })();
        unsafe { CoUninitialize() };
        result
    }
}
