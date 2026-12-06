use crate::win::{from_wide, wide};
use std::{mem::size_of, ptr::null_mut, sync::Arc};
use windows_sys::{Wdk::Graphics::Direct3D::*, Win32::Foundation::LUID};

pub(super) struct Adapter(u32);
impl Drop for Adapter {
    fn drop(&mut self) {
        unsafe { D3DKMTCloseAdapter(&D3DKMT_CLOSEADAPTER { hAdapter: self.0 }) };
    }
}

impl Adapter {
    pub fn open(high: u32, low: u32) -> Option<Self> {
        let mut info = D3DKMT_OPENADAPTERFROMLUID {
            AdapterLuid: LUID {
                HighPart: high as i32,
                LowPart: low,
            },
            ..Default::default()
        };
        (unsafe { D3DKMTOpenAdapterFromLuid(&mut info) } >= 0).then(|| Self(info.hAdapter))
    }
    fn query<T>(&self, kind: KMTQUERYADAPTERINFOTYPE, data: &mut T) -> bool {
        let mut info = D3DKMT_QUERYADAPTERINFO {
            hAdapter: self.0,
            Type: kind,
            pPrivateDriverData: (data as *mut T).cast(),
            PrivateDriverDataSize: size_of::<T>() as u32,
        };
        unsafe { D3DKMTQueryAdapterInfo(&mut info) >= 0 }
    }
    pub fn temperature(&self, physical: u32) -> Option<f64> {
        let mut data = D3DKMT_ADAPTER_PERFDATA {
            PhysicalAdapterIndex: physical,
            ..Default::default()
        };
        self.query(KMTQAITYPE_ADAPTERPERFDATA, &mut data)
            .then(|| decode_temperature(data.Temperature))
            .flatten()
    }
    pub fn location(&self) -> Option<Arc<str>> {
        let mut data = D3DKMT_ADAPTERADDRESS::default();
        self.query(KMTQAITYPE_ADAPTERADDRESS, &mut data).then(|| {
            format!(
                "PCI {}:{}:{}",
                data.BusNumber, data.DeviceNumber, data.FunctionNumber
            )
            .into()
        })
    }
    pub fn driver_date(&self, physical: u32) -> Option<Arc<str>> {
        use windows_sys::Win32::System::Registry::{
            HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RegGetValueW,
        };
        let mut buffer = [0u16; 1024];
        let mut length = buffer.len() as u32;
        let mut key = D3DKMT_QUERY_PHYSICAL_ADAPTER_PNP_KEY {
            PhysicalAdapterIndex: physical,
            PnPKeyType: D3DKMT_PNP_KEY_SOFTWARE,
            pDest: buffer.as_mut_ptr(),
            pCchDest: &mut length,
        };
        if !self.query(KMTQAITYPE_PHYSICALADAPTERPNPKEY, &mut key) || length as usize > buffer.len()
        {
            return None;
        }
        let path = from_wide(&buffer);
        let prefix = "\\Registry\\Machine\\";
        let path = if path
            .get(..prefix.len())
            .is_some_and(|p| p.eq_ignore_ascii_case(prefix))
        {
            &path[prefix.len()..]
        } else {
            &path
        };
        buffer.fill(0);
        let mut bytes = (buffer.len() * 2) as u32;
        if unsafe {
            RegGetValueW(
                HKEY_LOCAL_MACHINE,
                wide(path).as_ptr(),
                wide("DriverDate").as_ptr(),
                RRF_RT_REG_SZ,
                null_mut(),
                buffer.as_mut_ptr().cast(),
                &mut bytes,
            )
        } != 0
        {
            return None;
        }
        let date = from_wide(&buffer);
        (!date.is_empty()).then(|| date.into())
    }
}

fn decode_temperature(tenths_celsius: u32) -> Option<f64> {
    // Zero is commonly returned when a driver exposes no temperature sensor.
    (1..=2000)
        .contains(&tenths_celsius)
        .then_some(f64::from(tenths_celsius) / 10.0)
}

pub(super) fn feature_level(high: u32, low: u32) -> Option<Arc<str>> {
    use windows::Win32::{
        Foundation::{HMODULE, LUID},
        Graphics::{
            Direct3D::*,
            Direct3D11::*,
            Dxgi::{CreateDXGIFactory1, IDXGIAdapter, IDXGIFactory4},
        },
    };
    unsafe {
        let factory: IDXGIFactory4 = CreateDXGIFactory1().ok()?;
        let adapter: IDXGIAdapter = factory
            .EnumAdapterByLuid(LUID {
                HighPart: high as i32,
                LowPart: low,
            })
            .ok()?;
        use windows::Win32::Graphics::Direct3D12::*;
        // A null output asks the runtime to check support without creating a device.
        for level in [
            D3D_FEATURE_LEVEL_12_2,
            D3D_FEATURE_LEVEL_12_1,
            D3D_FEATURE_LEVEL_12_0,
            D3D_FEATURE_LEVEL_11_1,
            D3D_FEATURE_LEVEL_11_0,
        ] {
            if D3D12CreateDevice::<_, ID3D12Device>(&adapter, level, null_mut()).is_ok() {
                return Some(format!("{}.{:x}", level.0 >> 12, (level.0 >> 8) & 15).into());
            }
        }
        let mut level = D3D_FEATURE_LEVEL_9_1;
        let levels = [
            D3D_FEATURE_LEVEL_12_1,
            D3D_FEATURE_LEVEL_12_0,
            D3D_FEATURE_LEVEL_11_1,
            D3D_FEATURE_LEVEL_11_0,
            D3D_FEATURE_LEVEL_10_1,
            D3D_FEATURE_LEVEL_10_0,
            D3D_FEATURE_LEVEL_9_3,
            D3D_FEATURE_LEVEL_9_2,
            D3D_FEATURE_LEVEL_9_1,
        ];
        D3D11CreateDevice(
            &adapter,
            D3D_DRIVER_TYPE_UNKNOWN,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_FLAG(0),
            Some(&levels),
            D3D11_SDK_VERSION,
            None,
            Some(&mut level),
            None,
        )
        .ok()?;
        Some(format!("{}.{:x}", level.0 >> 12, (level.0 >> 8) & 15).into())
    }
}

#[cfg(test)]
#[path = "../../../../tests/task-manager/gpu-telemetry.rs"]
mod tests;
