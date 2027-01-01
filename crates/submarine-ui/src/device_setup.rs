//! Windows device auto-configuration — the Krisp-parity setup experience.
//!
//! Krisp needs no manual steps after install because it sets itself as the
//! system default microphone: meeting apps that follow the system default
//! (nearly all of them) then use it with zero selection. Windows has no
//! documented API for setting the default endpoint — every product doing
//! this uses the undocumented-but-stable IPolicyConfig COM interface (same
//! since Vista, corroborated across EarTrumpet, SoundSwitch and NirCmd).
//! Failure is graceful by design: worst case the user selects the device
//! manually, exactly as before.

/// The cable endpoint users select in meeting apps: the cable's playback
/// output appears as a *capture* device named "CABLE Output". Matched
/// loosely — the driver suffix varies by version.
pub(crate) const CABLE_CAPTURE_FRAGMENT: &str = "CABLE Output";

#[cfg(windows)]
mod imp {
    use windows::core::{GUID, Interface, PCWSTR};
    use windows::Win32::Media::Audio::*;
        use windows::Win32::System::Com::*;
    use windows::Win32::Devices::Properties::DEVPKEY_Device_FriendlyName;
    use windows::Win32::UI::Shell::PropertiesSystem::PROPERTYKEY;

    // Undocumented but stable since Vista: creates IPolicyConfig objects.
    const CLSID_POLICY_CONFIG: GUID = GUID::from_values(
        0x870af99c, 0x171d, 0x4f9e, [0xaf, 0x0d, 0xe6, 0x3d, 0xf4, 0x0c, 0x2b, 0xc9],
    );
    // Windows 10 1803+ IPolicyConfig interface id.
    const IID_IPOLICY_CONFIG: GUID = GUID::from_values(
        0xf8679f50, 0x850a, 0x41cf, [0x9c, 0x72, 0x43, 0x0f, 0x29, 0x02, 0x90, 0xc8],
    );

    // IPolicyConfig vtable layout corroborated across long-lived open
    // source projects (EarTrumpet, SoundSwitch): IUnknown plus the methods
    // in this exact order; SetDefaultEndpoint at index 13.
    #[repr(C)]
    struct IPolicyConfigVtbl {
        _query_interface: usize,
        _add_ref: usize,
        release: usize,
        _get_mix_format: usize,
        _get_device_format: usize,
        _reset_device_format: usize,
        _set_device_format: usize,
        _get_processing_period: usize,
        _set_processing_period: usize,
        _get_share_mode: usize,
        _set_share_mode: usize,
        _get_property_value: usize,
        _set_property_value: usize,
        set_default_endpoint: usize,
        _set_endpoint_visibility: usize,
    }

    #[allow(unsafe_op_in_unsafe_fn)]
    unsafe fn set_default_endpoint(device_id: &str) -> Result<(), String> {
        // The typed CoCreateInstance requires the Interface trait, which
        // IPolicyConfig cannot implement without generated bindings — so
        // create as IUnknown (valid for every COM object) and query the
        // policy interface through the documented IUnknown vtable.
        let unknown: windows::core::IUnknown =
            CoCreateInstance(&CLSID_POLICY_CONFIG, None, CLSCTX_INPROC_SERVER)
                .map_err(|_| "policy config unavailable".to_string())?;
        type QueryInterface = unsafe extern "system" fn(
            *mut core::ffi::c_void,
            *const GUID,
            *mut *mut core::ffi::c_void,
        ) -> windows::core::HRESULT;
        let unknown_vtable = *(unknown.as_raw() as *const *const windows::core::IUnknown_Vtbl);
        let query: QueryInterface = std::mem::transmute((*unknown_vtable).QueryInterface);
        let mut policy: *mut core::ffi::c_void = std::ptr::null_mut();
        let hr = query(unknown.as_raw(), &IID_IPOLICY_CONFIG, &mut policy);
        if hr.is_err() || policy.is_null() {
            return Err("policy interface missing".to_string());
        }
        let vtable = *(policy as *const *const IPolicyConfigVtbl);
        type Setter = unsafe extern "system" fn(*mut core::ffi::c_void, PCWSTR, i32) -> windows::core::HRESULT;
        let setter: Setter = std::mem::transmute((*vtable).set_default_endpoint);
        let wide: Vec<u16> = device_id.encode_utf16().chain(std::iter::once(0)).collect();
        // 0 = eConsole — the default nearly all modern meeting apps follow.
        let result = setter(policy, PCWSTR(wide.as_ptr()), 0);
        type Release = unsafe extern "system" fn(*mut core::ffi::c_void) -> u32;
        let release: Release = std::mem::transmute((*vtable).release);
        release(policy);
        if result.is_err() {
            Err("SetDefaultEndpoint rejected".to_string())
        } else {
            Ok(())
        }
    }

    #[allow(unsafe_op_in_unsafe_fn)]
    pub(crate) unsafe fn set_cable_as_default_mic_imp() -> Result<(), String> {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let enumerator: IMMDeviceEnumerator =
                CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)
                    .map_err(|_| "no device enumerator".to_string())?;
            let devices = enumerator
                .EnumAudioEndpoints(eCapture, DEVICE_STATE_ACTIVE)
                .map_err(|_| "no capture endpoints".to_string())?;
            let count = devices.GetCount().map_err(|_| "endpoint count".to_string())?;
            for index in 0..count {
                let Ok(device) = devices.Item(index) else {
                    continue;
                };
                let Ok(props) = device.OpenPropertyStore(STGM_READ) else {
                    continue;
                };
                let key: &PROPERTYKEY = unsafe { &*(&DEVPKEY_Device_FriendlyName as *const _ as *const PROPERTYKEY) };
                let Ok(value) = props.GetValue(key) else {
                    continue;
                };
                let name = value.to_string();
                if !name.contains(super::CABLE_CAPTURE_FRAGMENT) {
                    continue;
                }
                let id = device
                    .GetId()
                    .map_err(|_| "cable endpoint id unreadable".to_string())?;
                let id_string = id
                    .to_string()
                    .map_err(|_| "endpoint id encoding".to_string())?;
                return set_default_endpoint(&id_string);
            }
            Err("virtual cable not installed".to_string())
        }
    }
}

/// Set the virtual cable as the system default microphone so meeting apps
/// use Submarine with zero manual selection. Graceful error when the cable
/// is missing or the call fails — manual selection remains the fallback.
pub(crate) fn set_cable_as_default_mic() -> Result<(), String> {
    #[cfg(windows)]
    {
        unsafe { imp::set_cable_as_default_mic_imp() }
    }
    #[cfg(not(windows))]
    {
        Err("only needed on Windows".to_string())
    }
}
