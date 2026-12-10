//! Effective packaged startup task state as exposed to Windows Task Manager.
//! This internal WinRT contract is optional. Registry enumeration also works without it.
use std::{collections::HashMap, ffi::c_void, io, ptr::null_mut, sync::Arc};
use windows::core::{
    GUID, HRESULT, HSTRING, IInspectable_Vtbl, IUnknown, Interface, Result, RuntimeName,
    RuntimeType, Type, factory, imp::ConstBuffer,
};
use windows_collections::IVectorView;
use windows_future::IAsyncOperation;

#[derive(Clone, Debug)]
pub(super) struct Properties {
    pub(super) state: u32,
    pub(super) executable: Arc<str>,
}

type Raw = *mut c_void;
type StringGetter = unsafe extern "system" fn(Raw, *mut HSTRING) -> HRESULT;

#[repr(transparent)]
#[derive(Clone)]
struct Task(IUnknown);
#[repr(C)]
struct TaskVtable {
    base: IInspectable_Vtbl,
    set_state_async: unsafe extern "system" fn(Raw, i32, *mut Raw) -> HRESULT,
    unused_time_name_publisher_and_logo: [usize; 4],
    app_user_model_id: StringGetter,
    executable: StringGetter,
    unused_package_and_logo: [usize; 3],
    state: unsafe extern "system" fn(Raw, *mut u32) -> HRESULT,
    unused: usize,
    task_id: StringGetter,
}
unsafe impl Interface for Task {
    type Vtable = TaskVtable;
    const IID: GUID = GUID::from_u128(0x22aa83c0_1615_4f47_aaee_a63a926da3af);
}
impl RuntimeName for Task {
    const NAME: &'static str = "Windows.ApplicationModel.Internal.StartupTaskInternal";
}
impl RuntimeType for Task {
    const SIGNATURE: ConstBuffer = ConstBuffer::from_slice(
        b"rc(Windows.ApplicationModel.Internal.StartupTaskInternal;{22aa83c0-1615-4f47-aaee-a63a926da3af})",
    );
}

#[repr(transparent)]
#[derive(Clone)]
struct Statics(IUnknown);
#[repr(C)]
struct StaticsVtable {
    base: IInspectable_Vtbl,
    all_async: unsafe extern "system" fn(Raw, *mut Raw) -> HRESULT,
}
unsafe impl Interface for Statics {
    type Vtable = StaticsVtable;
    const IID: GUID = GUID::from_u128(0x9a3392ce_bb67_4d5d_a130_59b6ca9ee5a3);
}

impl Task {
    fn all() -> Result<IVectorView<Self>> {
        let factory = factory::<Self, Statics>()?;
        let mut raw = null_mut();
        unsafe {
            (factory.vtable().all_async)(factory.as_raw(), &mut raw).ok()?;
            IAsyncOperation::<IVectorView<Self>>::from_abi(raw)?.join()
        }
    }

    fn string(&self, getter: StringGetter) -> Result<String> {
        let mut text = HSTRING::new();
        unsafe { getter(self.as_raw(), &mut text).ok()? };
        Ok(text.to_string_lossy())
    }

    fn key(&self) -> Result<String> {
        let aumid = self.string(self.vtable().app_user_model_id)?;
        let family = aumid.split_once('!').map_or("", |(family, _)| family);
        Ok(key(family, &self.string(self.vtable().task_id)?))
    }

    fn properties(&self) -> Result<Properties> {
        let mut state = 0;
        unsafe { (self.vtable().state)(self.as_raw(), &mut state).ok()? };
        Ok(Properties {
            state,
            executable: self.string(self.vtable().executable)?.into(),
        })
    }

    fn set_state(&self, enabled: bool) -> Result<i32> {
        let desired = if enabled { 2 } else { 1 };
        let mut raw = null_mut();
        unsafe {
            (self.vtable().set_state_async)(self.as_raw(), desired, &mut raw).ok()?;
            Ok(
                IAsyncOperation::<windows::ApplicationModel::StartupTaskState>::from_abi(raw)?
                    .join()?
                    .0,
            )
        }
    }
}

pub(super) fn key(family: &str, task: &str) -> String {
    format!("{family}\\{task}").to_lowercase()
}

pub(super) fn inventory() -> Result<HashMap<String, Properties>> {
    let tasks = Task::all()?;
    let mut result = HashMap::new();
    for index in 0..tasks.Size()?.min(2048) {
        if let Ok(task) = tasks.GetAt(index)
            && let (Ok(key), Ok(properties)) = (task.key(), task.properties())
        {
            result.insert(key, properties);
        }
    }
    Ok(result)
}

pub(super) fn change(
    family: &str,
    id: &str,
    current: impl Fn(&Properties) -> bool,
    enabled: bool,
) -> io::Result<()> {
    let wanted = key(family, id);
    let tasks = Task::all().map_err(io::Error::other)?;
    for index in 0..tasks.Size().map_err(io::Error::other)?.min(2048) {
        let task = tasks.GetAt(index).map_err(io::Error::other)?;
        if task.key().map_err(io::Error::other)? != wanted {
            continue;
        }
        if !current(&task.properties().map_err(io::Error::other)?) {
            return Err(io::Error::other(crate::i18n::text(
                "启动任务或系统策略已改变，请刷新后重试",
            )));
        }
        let actual = task.set_state(enabled).map_err(io::Error::other)?;
        if (enabled && actual == 2) || (!enabled && matches!(actual, 0 | 1)) {
            return Ok(());
        }
        return Err(io::Error::other(crate::i18n::text(
            "Windows 未更改此启动任务的有效状态",
        )));
    }
    Err(io::Error::new(
        io::ErrorKind::NotFound,
        crate::i18n::text("Windows 中已无此启动任务"),
    ))
}
