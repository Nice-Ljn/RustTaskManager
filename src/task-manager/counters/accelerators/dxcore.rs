use std::ffi::{CStr, c_void};
use std::mem::size_of;
use std::ptr::{NonNull, null_mut};
use std::sync::Arc;

use windows_sys::Win32::Foundation::LUID;
use windows_sys::core::{GUID, HRESULT, IUnknown_Vtbl};

use crate::model::{AcceleratorInfo, DeviceKind};

// Interface IDs, adapter attributes and vtable prefixes from dxcore_interface.h.
const FACTORY: GUID = GUID::from_u128(0x78ee5945_c36e_4b13_a669_005dd11c0f06);
const ADAPTER_LIST: GUID = GUID::from_u128(0x526c7776_40e9_459b_b711_f32ad76dfc28);
const ADAPTER: GUID = GUID::from_u128(0xf0db4c7f_fe5a_42a2_bd62_f2a6cf6fc83e);
const HARDWARE_GPU: GUID = GUID::from_u128(0xb69eb219_3ded_4464_979f_a00bd4687006);
const HARDWARE_NPU: GUID = GUID::from_u128(0xd46140c4_add7_451b_9e56_06fe8c3b58ed);
const D3D11_GRAPHICS: GUID = GUID::from_u128(0x8c47866b_7583_450d_f0f0_6bada895af4b);

const INSTANCE_LUID: u32 = 0;
const DRIVER_VERSION: u32 = 1;
const KMD_MODEL_VERSION: u32 = 4;
const DEDICATED_ADAPTER_MEMORY: u32 = 7;
const SHARED_SYSTEM_MEMORY: u32 = 9;
const DRIVER_DESCRIPTION: u32 = 2;
const IS_HARDWARE: u32 = 11;
const PHYSICAL_ADAPTER_COUNT: u32 = 15;

#[link(name = "dxcore")]
unsafe extern "system" {
    fn DXCoreCreateAdapterFactory(iid: *const GUID, factory: *mut *mut c_void) -> HRESULT;
}

#[repr(C)]
struct FactoryVtable {
    unknown: IUnknown_Vtbl,
    create_adapter_list: unsafe extern "system" fn(
        *mut c_void,
        u32,
        *const GUID,
        *const GUID,
        *mut *mut c_void,
    ) -> HRESULT,
}

#[repr(C)]
struct ListVtable {
    unknown: IUnknown_Vtbl,
    get_adapter:
        unsafe extern "system" fn(*mut c_void, u32, *const GUID, *mut *mut c_void) -> HRESULT,
    get_adapter_count: unsafe extern "system" fn(*mut c_void) -> u32,
    is_stale: unsafe extern "system" fn(*mut c_void) -> bool,
}

#[repr(C)]
struct AdapterVtable {
    unknown: IUnknown_Vtbl,
    _is_valid: unsafe extern "system" fn(*mut c_void) -> bool,
    _is_attribute_supported: unsafe extern "system" fn(*mut c_void, *const GUID) -> bool,
    _is_property_supported: unsafe extern "system" fn(*mut c_void, u32) -> bool,
    get_property: unsafe extern "system" fn(*mut c_void, u32, usize, *mut c_void) -> HRESULT,
    get_property_size: unsafe extern "system" fn(*mut c_void, u32, *mut usize) -> HRESULT,
}

struct Interface<Vtable>(NonNull<*const Vtable>);

impl<Vtable> Interface<Vtable> {
    // The caller requests the IID corresponding to Vtable and transfers one COM reference.
    unsafe fn receive(call: impl FnOnce(*mut *mut c_void) -> HRESULT) -> Option<Self> {
        let mut pointer = null_mut();
        if call(&mut pointer) < 0 {
            return None;
        }
        NonNull::new(pointer.cast()).map(Self)
    }

    fn raw(&self) -> *mut c_void {
        self.0.as_ptr().cast()
    }

    fn vtable(&self) -> &Vtable {
        unsafe { &**self.0.as_ptr() }
    }
}

impl<Vtable> Drop for Interface<Vtable> {
    fn drop(&mut self) {
        let unknown = unsafe { &**self.0.cast::<*const IUnknown_Vtbl>().as_ptr() };
        unsafe { (unknown.Release)(self.raw()) };
    }
}

pub(super) struct AdapterInfo {
    pub(super) luid: (u32, u32),
    pub(super) kind: DeviceKind,
    pub(super) is_hardware: bool,
    pub(super) physical_count: u32,
    pub(super) name: Option<Arc<str>>,
    pub(super) details: Arc<AcceleratorInfo>,
}

pub(super) struct Inventory {
    graphics: Option<Interface<ListVtable>>,
    neural: Option<Interface<ListVtable>>,
}

impl Inventory {
    pub(super) fn open() -> Option<Self> {
        let factory = unsafe {
            Interface::<FactoryVtable>::receive(|output| {
                DXCoreCreateAdapterFactory(&FACTORY, output)
            })
        }?;
        let list = |attribute: &GUID| unsafe {
            Interface::<ListVtable>::receive(|output| {
                (factory.vtable().create_adapter_list)(
                    factory.raw(),
                    1,
                    attribute,
                    &ADAPTER_LIST,
                    output,
                )
            })
        };
        // Newer systems expose explicit hardware types. Older DXCore versions
        // enumerate render-capable GPUs by their Direct3D graphics attribute.
        let graphics = list(&HARDWARE_GPU)
            .filter(|list| list.count() > 0)
            .or_else(|| list(&D3D11_GRAPHICS));
        let neural = list(&HARDWARE_NPU);
        (graphics.is_some() || neural.is_some()).then_some(Self { graphics, neural })
    }

    pub(super) fn is_stale(&self) -> bool {
        [&self.graphics, &self.neural]
            .into_iter()
            .flatten()
            .any(|list| unsafe { (list.vtable().is_stale)(list.raw()) })
    }

    pub(super) fn adapters(&self) -> impl Iterator<Item = AdapterInfo> + '_ {
        [
            (DeviceKind::Gpu, self.graphics.as_ref()),
            (DeviceKind::Npu, self.neural.as_ref()),
        ]
        .into_iter()
        .filter_map(|(kind, list)| Some((kind, list?)))
        .flat_map(|(kind, list)| {
            (0..list.count()).filter_map(move |index| list.adapter(index)?.info(kind))
        })
    }
}

impl Interface<ListVtable> {
    fn count(&self) -> u32 {
        unsafe { (self.vtable().get_adapter_count)(self.raw()) }
    }

    fn adapter(&self, index: u32) -> Option<Interface<AdapterVtable>> {
        unsafe {
            Interface::receive(|output| {
                (self.vtable().get_adapter)(self.raw(), index, &ADAPTER, output)
            })
        }
    }
}

impl Interface<AdapterVtable> {
    fn info(&self, kind: DeviceKind) -> Option<AdapterInfo> {
        let mut luid = LUID::default();
        let mut hardware = 0_u8;
        let mut physical_count = 1_u32;
        unsafe {
            self.property(INSTANCE_LUID, &mut luid).then_some(())?;
            self.property(IS_HARDWARE, &mut hardware).then_some(())?;
            if !self.property(PHYSICAL_ADAPTER_COUNT, &mut physical_count) {
                physical_count = 1;
            }
        }
        Some(AdapterInfo {
            luid: (luid.HighPart as u32, luid.LowPart),
            kind,
            is_hardware: hardware != 0,
            physical_count,
            name: self.description(),
            details: Arc::new(self.details(physical_count)),
        })
    }

    fn details(&self, physical_count: u32) -> AcceleratorInfo {
        let mut driver = 0u64;
        let mut model = 0u32;
        let mut dedicated = 0u64;
        let mut shared = 0u64;
        AcceleratorInfo {
            driver_version: (unsafe { self.property(DRIVER_VERSION, &mut driver) }).then(|| {
                format!(
                    "{}.{}.{}.{}",
                    driver >> 48,
                    (driver >> 32) & 0xffff,
                    (driver >> 16) & 0xffff,
                    driver & 0xffff
                )
                .into()
            }),
            driver_model: (unsafe { self.property(KMD_MODEL_VERSION, &mut model) })
                .then(|| format!("WDDM {}.{}", model / 1000, model % 1000 / 100).into()),
            // DXCore memory capacities describe the logical adapter, not individual linked devices.
            dedicated_capacity: (physical_count == 1
                && unsafe { self.property(DEDICATED_ADAPTER_MEMORY, &mut dedicated) })
            .then_some(dedicated),
            shared_capacity: (physical_count == 1
                && unsafe { self.property(SHARED_SYSTEM_MEMORY, &mut shared) })
            .then_some(shared),
            ..AcceleratorInfo::default()
        }
    }

    // T must match the documented type of the requested DXCore property.
    unsafe fn property<T>(&self, property: u32, value: &mut T) -> bool {
        unsafe {
            (self.vtable().get_property)(
                self.raw(),
                property,
                size_of::<T>(),
                (value as *mut T).cast(),
            ) >= 0
        }
    }

    fn description(&self) -> Option<Arc<str>> {
        let mut length = 0;
        let mut bytes = [0; 512];
        unsafe {
            if (self.vtable().get_property_size)(self.raw(), DRIVER_DESCRIPTION, &mut length) < 0 {
                return None;
            }
            let description = bytes.get_mut(..length)?;
            if (self.vtable().get_property)(
                self.raw(),
                DRIVER_DESCRIPTION,
                description.len(),
                description.as_mut_ptr().cast(),
            ) < 0
            {
                return None;
            }
            let text = CStr::from_bytes_until_nul(description).ok()?;
            let text = text.to_string_lossy();
            let name = text.trim();
            (!name.is_empty()).then(|| Arc::from(name))
        }
    }
}
