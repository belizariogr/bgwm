//! Stops the pop-up with the workspace name ("Desktop 2") that Windows 11 shows on a switch.
//!
//! Windows has no setting for it. On every switch `twinui.dll`, inside Explorer, asks the
//! shell for the name of the current workspace and shows it, unless the request fails. This
//! library makes it fail for that one caller, so the pop-up never starts. Volume, brightness
//! and the names in Task View take other paths and are not touched.
//!
//! BGWM loads it into Explorer with `SetWindowsHookExW`. Windows unloads it when BGWM exits
//! or crashes, and `DllMain` then puts the original function back.
//!
//! Everything here runs inside Explorer: nothing may panic, block or allocate for long. If
//! Windows changes the interface, its identifier changes too and nothing is replaced.

#![allow(non_snake_case)]

use std::ffi::c_void;
use std::ptr::null_mut;
use std::sync::atomic::{AtomicPtr, AtomicU32, AtomicU64, Ordering};

use windows::core::{w, Interface, GUID, HRESULT, PCWSTR};
use windows::Win32::Foundation::{
    BOOL, E_ABORT, HINSTANCE, HMODULE, LPARAM, LRESULT, TRUE, WPARAM,
};
use windows::Win32::System::Com::{
    CoCreateInstance, IServiceProvider, CLSCTX_INPROC_SERVER, CLSCTX_LOCAL_SERVER,
};
use windows::Win32::System::LibraryLoader::{
    GetModuleHandleExW, GetModuleHandleW, GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS,
    GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
};
use windows::Win32::System::Memory::{VirtualProtect, PAGE_PROTECTION_FLAGS, PAGE_READWRITE};
use windows::Win32::System::SystemInformation::GetTickCount64;
use windows::Win32::System::SystemServices::DLL_PROCESS_DETACH;
use windows::Win32::UI::WindowsAndMessaging::CallNextHookEx;

const CLSID_IMMERSIVE_SHELL: GUID = GUID::from_u128(0xc2f03a33_21f5_47fa_b4bb_156362a2f239);
/// `IVirtualDesktopAccessibility`, also the identifier of its service.
const IID_ACCESSIBILITY: GUID = GUID::from_u128(0x9975b71d_0a84_4909_bdde_b455bbfa55c6);
/// Position of `GetCurrentDesktopName(BSTR*)`, right after the methods of `IUnknown`.
const GET_NAME: usize = 3;

/// The shell may not offer the service yet right after sign-in.
const ATTEMPTS: u32 = 60;
const RETRY_MS: u64 = 1000;

type GetName = unsafe extern "system" fn(*mut c_void, *mut *mut u16) -> HRESULT;

/// Where the function pointer was replaced, or null.
static SLOT: AtomicPtr<*mut c_void> = AtomicPtr::new(null_mut());
static ORIGINAL: AtomicPtr<c_void> = AtomicPtr::new(null_mut());
static ATTEMPTS_LEFT: AtomicU32 = AtomicU32::new(ATTEMPTS);
static NEXT_ATTEMPT: AtomicU64 = AtomicU64::new(0);

#[link(name = "kernel32")]
extern "system" {
    fn RtlCaptureStackBackTrace(
        skip: u32,
        count: u32,
        frames: *mut *mut c_void,
        hash: *mut u32,
    ) -> u16;
}

/// Installed by BGWM on the shell thread of Explorer, which runs it for every message.
///
/// # Safety
/// Only Windows calls it, as a `WH_GETMESSAGE` procedure.
#[no_mangle]
pub unsafe extern "system" fn bgwm_message_hook(
    code: i32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if SLOT.load(Ordering::Acquire).is_null() && ATTEMPTS_LEFT.load(Ordering::Relaxed) > 0 {
        let now = GetTickCount64();
        if now >= NEXT_ATTEMPT.load(Ordering::Relaxed) {
            // Set first: the calls below may deliver messages and come back here.
            NEXT_ATTEMPT.store(now + RETRY_MS, Ordering::Relaxed);
            ATTEMPTS_LEFT.fetch_sub(1, Ordering::Relaxed);
            let _ = replace_get_name();
        }
    }
    CallNextHookEx(None, code, wparam, lparam)
}

unsafe fn replace_get_name() -> Option<()> {
    let shell: IServiceProvider = CoCreateInstance(
        &CLSID_IMMERSIVE_SHELL,
        None,
        CLSCTX_INPROC_SERVER | CLSCTX_LOCAL_SERVER,
    )
    .ok()?;
    let mut service = null_mut::<c_void>();
    (shell.vtable().QueryService)(
        shell.as_raw(),
        &IID_ACCESSIBILITY,
        &IID_ACCESSIBILITY,
        &mut service,
    )
    .ok()
    .ok()?;
    if service.is_null() {
        return None;
    }
    let service = windows::core::IUnknown::from_raw(service);

    let vtable = *(service.as_raw() as *const *mut *mut c_void);
    let slot = vtable.add(GET_NAME);
    // The object itself, not a COM proxy, whose table is shared by other interfaces.
    let implementation = module(w!("twinui.pcshell.dll"))?;
    if module_of(slot.cast()) != Some(implementation) || module_of(*slot) != Some(implementation) {
        return None;
    }

    ORIGINAL.store(*slot, Ordering::Release);
    write(slot, get_name as GetName as *mut c_void)?;
    SLOT.store(slot, Ordering::Release);
    Some(())
}

/// Takes the place of `IVirtualDesktopAccessibility::GetCurrentDesktopName`.
unsafe extern "system" fn get_name(this: *mut c_void, name: *mut *mut u16) -> HRESULT {
    let mut caller = null_mut();
    RtlCaptureStackBackTrace(1, 1, &mut caller, null_mut());
    let popup = module(w!("twinui.dll"));
    if popup.is_some() && module_of(caller) == popup && !name.is_null() {
        // Must be an error: `twinui.dll` crashes Explorer on a null or empty name.
        *name = null_mut();
        return E_ABORT;
    }
    let original: GetName = std::mem::transmute(ORIGINAL.load(Ordering::Acquire));
    original(this, name)
}

fn module(name: PCWSTR) -> Option<HMODULE> {
    // SAFETY: `name` is a literal.
    unsafe { GetModuleHandleW(name).ok() }
}

fn module_of(address: *const c_void) -> Option<HMODULE> {
    let mut module = HMODULE::default();
    // SAFETY: with this flag the address is only looked up, never read.
    unsafe {
        GetModuleHandleExW(
            GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
            PCWSTR(address.cast()),
            &mut module,
        )
        .ok()?;
    }
    Some(module)
}

/// # Safety
/// `slot` must be an entry of a loaded function table.
unsafe fn write(slot: *mut *mut c_void, function: *mut c_void) -> Option<()> {
    let size = std::mem::size_of::<*mut c_void>();
    let mut protection = PAGE_PROTECTION_FLAGS::default();
    VirtualProtect(slot.cast(), size, PAGE_READWRITE, &mut protection).ok()?;
    // Aligned pointers are written in one step, so a concurrent call sees either function.
    (*slot.cast::<AtomicPtr<c_void>>()).store(function, Ordering::SeqCst);
    let _ = VirtualProtect(slot.cast(), size, protection, &mut protection);
    Some(())
}

/// # Safety
/// Only Windows calls it.
#[no_mangle]
pub unsafe extern "system" fn DllMain(
    _module: HINSTANCE,
    reason: u32,
    _reserved: *mut c_void,
) -> BOOL {
    if reason == DLL_PROCESS_DETACH {
        let slot = SLOT.swap(null_mut(), Ordering::AcqRel);
        if !slot.is_null() {
            let _ = write(slot, ORIGINAL.load(Ordering::Acquire));
        }
    }
    TRUE
}
