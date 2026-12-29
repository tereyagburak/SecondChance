use std::ffi::c_void;
use windows::core::{GUID, HRESULT, Interface, PCWSTR, PWSTR};
use windows::Win32::Media::Audio::{
    eCommunications, eConsole, eMultimedia, eRender, ERole, IMMDeviceEnumerator,
    MMDeviceEnumerator, DEVICE_STATE_ACTIVE,
};
use windows::Win32::System::Com::StructuredStorage::PropVariantClear;
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_ALL, STGM_READ};
use windows::Win32::UI::Shell::PropertiesSystem::PROPERTYKEY;

const CLSID_POLICY_CONFIG_CLIENT: GUID = GUID::from_u128(0x870af99c_171d_4f9e_af0d_e63df40c2bc9);
const IID_IPOLICY_CONFIG: GUID = GUID::from_u128(0xf8679f50_850a_41cf_9c72_430f290290c8);

const PKEY_DEVICE_FRIENDLY_NAME: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0xa45c254e_df1c_4efd_8020_67d146a850e0),
    pid: 14,
};

#[derive(Debug, Clone)]
pub struct AudioOutputInfo {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone)]
pub struct AudioSwitchResult {
    pub name: String,
    pub index: usize,
    pub total: usize,
}

// Stable Windows Vista..11 undocumented COM vtable for switching default audio endpoints
#[repr(C)]
struct IPolicyConfigVtbl {
    query_interface:
        unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> HRESULT,
    add_ref: unsafe extern "system" fn(*mut c_void) -> u32,
    release: unsafe extern "system" fn(*mut c_void) -> u32,
    get_mix_format: *const c_void,
    get_device_format: *const c_void,
    reset_device_format: *const c_void,
    set_device_format: *const c_void,
    get_processing_period: *const c_void,
    set_processing_period: *const c_void,
    get_share_mode: *const c_void,
    set_share_mode: *const c_void,
    get_property_value: *const c_void,
    set_property_value: *const c_void,
    set_default_endpoint: unsafe extern "system" fn(*mut c_void, PCWSTR, ERole) -> HRESULT,
    set_endpoint_visibility: *const c_void,
}

fn set_default_endpoint(device_id: &str) -> Result<(), String> {
    unsafe {
        let mut raw_ptr: *mut c_void = std::ptr::null_mut();
        let hr = CoCreateInstance::<_, windows::core::IUnknown>(
            &CLSID_POLICY_CONFIG_CLIENT,
            None,
            CLSCTX_ALL,
        )
        .map_err(|_| "Ses çıkış yöneticisi başlatılamadı.".to_string())?;

        let qi = hr.query(&IID_IPOLICY_CONFIG, &mut raw_ptr);
        if qi.is_err() || raw_ptr.is_null() {
            return Err("Ses çıkış arayüzü desteklenmiyor.".to_string());
        }

        let vtbl = *(raw_ptr as *const *const IPolicyConfigVtbl);
        let wide: Vec<u16> = device_id
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();

        let mut any_ok = false;
        for role in [eConsole, eMultimedia, eCommunications] {
            if ((*vtbl).set_default_endpoint)(raw_ptr, PCWSTR(wide.as_ptr()), role).is_ok() {
                any_ok = true;
            }
        }
        ((*vtbl).release)(raw_ptr);

        if any_ok {
            Ok(())
        } else {
            Err("Varsayılan ses çıkışı değiştirilemedi.".to_string())
        }
    }
}

pub fn list_active_outputs() -> Result<Vec<AudioOutputInfo>, String> {
    unsafe {
        let enumerator: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)
                .map_err(|_| "Ses aygıtı yöneticisine ulaşılamadı.".to_string())?;
        let collection = enumerator
            .EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)
            .map_err(|_| "Ses çıkışları listelenemedi.".to_string())?;
        let count = collection.GetCount().unwrap_or(0);

        let mut outputs = Vec::new();
        for i in 0..count {
            let Ok(device) = collection.Item(i) else {
                continue;
            };
            let Ok(id_pwstr): Result<PWSTR, _> = device.GetId() else {
                continue;
            };
            let id = id_pwstr.to_string().unwrap_or_default();
            if id.is_empty() {
                continue;
            }

            let mut name = format!("Ses Çıkışı {}", outputs.len() + 1);
            if let Ok(store) = device.OpenPropertyStore(STGM_READ) {
                if let Ok(mut pv) = store.GetValue(&PKEY_DEVICE_FRIENDLY_NAME) {
                    let s = pv.to_string();
                    let _ = PropVariantClear(&mut pv);
                    if !s.trim().is_empty() {
                        name = s.trim().to_string();
                    }
                }
            }
            outputs.push(AudioOutputInfo { id, name });
        }
        Ok(outputs)
    }
}

fn current_default_output_id() -> Option<String> {
    unsafe {
        let enumerator: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok()?;
        let device = enumerator
            .GetDefaultAudioEndpoint(eRender, eMultimedia)
            .ok()?;
        let id_pwstr: PWSTR = device.GetId().ok()?;
        let id = id_pwstr.to_string().ok()?;
        if id.is_empty() {
            None
        } else {
            Some(id)
        }
    }
}

pub fn cycle_audio_output(forward: bool) -> Result<AudioSwitchResult, String> {
    let outputs = list_active_outputs()?;
    if outputs.is_empty() {
        return Err("Etkin ses çıkış aygıtı bulunamadı.".to_string());
    }
    if outputs.len() == 1 {
        return Ok(AudioSwitchResult {
            name: outputs[0].name.clone(),
            index: 0,
            total: 1,
        });
    }

    let cur_id = current_default_output_id();
    let cur_idx = cur_id
        .and_then(|id| outputs.iter().position(|d| d.id == id))
        .unwrap_or(0);
    let next_idx = if forward {
        (cur_idx + 1) % outputs.len()
    } else {
        (cur_idx + outputs.len() - 1) % outputs.len()
    };

    let target = &outputs[next_idx];
    set_default_endpoint(&target.id)?;
    Ok(AudioSwitchResult {
        name: target.name.clone(),
        index: next_idx,
        total: outputs.len(),
    })
}
