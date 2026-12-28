//! Shows D3D12's pictures through a D3D11 device on the same adapter.
//!
//! Once a D3D12 device has drawn and presented three pictures, a thread of AMD's driver
//! (`amdxc64.dll`) polls without rest until the device is dropped: 0.5 to 1 core for a window in
//! which nothing moves. A device that draws but never presents stays quiet, so D3D12 draws into a
//! shared picture, and a D3D11 device owns the swap chain, copies the picture and presents it.
//!
//! One picture is enough. The two devices take turns with it on the GPU, through two shared fences:
//! D3D12 signals that it has drawn, D3D11 waits, copies and signals, D3D12 waits before it goes on.
//! The picture always holds the last frame, which is never older than what the back buffer of the
//! same turn would hold, so a caller that redraws what changed over the last `buffer_count` frames
//! stays right. Of it only what changed since the last present is copied: unlike with D3D12, DXGI
//! itself brings the rest of a D3D11 back buffer up to date from the dirty rectangles.
//!
//! When D3D11 fails, the D3D12 device is removed for real (`fail`). That is the one failure every
//! owner already answers in full and from any state: it is woken, makes a new device and new
//! surfaces, and draws everything again. The process presents from D3D12 from then on.

#![allow(unsafe_code)]

use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::time::Duration;

use rune_win32::Win32::Foundation::{CloseHandle, HANDLE, LUID, RECT};
use rune_win32::Win32::System::Threading::{INFINITE, SetEvent, WaitForSingleObject};

use crate::d3d11_interop::{
    D3d11Device, SharedFence, SharedRenderTarget, create_d3d11_device_for_luid, create_shared_fence,
    create_shared_render_target,
};
use crate::dx12::device::Dx12Device;
use crate::dx12::exports::surface::tell_device_lost;
use crate::dx12::map_texture_format_typeless;
use crate::dx12::sync::{Dx12SyncState, WinEvent};
use crate::types;
use crate::win_com::d3d12::ID3D12Device5;
use crate::win_com::dxgi::IDXGISwapChain3;
use crate::win_com::{
    ComResult, D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE, D3D11_BOX,
    D3D11_RESOURCE_MISC_SHARED, D3D11_RESOURCE_MISC_SHARED_NTHANDLE, D3D11_TEXTURE2D_DESC,
    D3D11_USAGE_DEFAULT, D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET,
    D3D12_RESOURCE_FLAG_ALLOW_SIMULTANEOUS_ACCESS, DXGI_FORMAT, DXGI_SAMPLE_DESC, DxWrapper,
    HResult, ID3D11Device5, ID3D11Multithread, ID3D11Texture2D, ID3D12CommandQueue, ID3D12Device,
    ID3D12Resource, IDXGIResource1,
};

/// `1` shows every adapter's pictures through D3D11, `0` none. Unset: AMD hardware only. To test
/// failures, `fail:N` breaks a surface's `N`th present, `lose:N` loses the D3D11 device right after
/// it, with the copy still queued, and `max:N` before the copy, with the lost device's fence letting
/// D3D12 go on well before the owner is told. `unprotected` stands for a D3D11 device without
/// multithread protection.
const ENV: &str = "RUNE_D3D11_PRESENT";
const AMD: u32 = 0x1002;
/// `DXGI_ERROR_DEVICE_REMOVED`.
const DEVICE_REMOVED: HResult = HResult(0x887A_0005_u32 as i32);
/// Losing both devices before this many pictures counts against D3D11: it may be the cause.
const PROVEN: u64 = 60;

/// Set once D3D11 has failed. New devices then present by themselves. Held while a device is
/// removed: a second removal, also of another device on the card, returns before the first is done.
static GAVE_UP: Mutex<bool> = Mutex::new(false);

/// The D3D11 device that presents. One serves all surfaces of a D3D12 device, on any thread, and
/// goes when that device does.
pub(crate) struct PresentDevice {
    d3d11: D3d11Device,
    d3d12: ID3D12Device5,
    /// Signalled by D3D12's queue only.
    drawn: SharedFence,
    /// Signalled by D3D11 only.
    copied: SharedFence,
    /// The last turn. Held while a turn is queued, so that both fences only ever rise.
    turn: Mutex<u64>,
    removal: Arc<Removal>,
    cookie: u32,
}

// SAFETY: made with multithread protection, so D3D11 serializes the calls on its one context; the
// other interfaces are free-threaded.
unsafe impl Send for PresentDevice {}
// SAFETY: as above.
unsafe impl Sync for PresentDevice {}

/// Set by the system when either device is lost, and by us to end the thread that waits for it.
struct Removal {
    event: WinEvent,
    closing: AtomicBool,
}

/// Where a D3D12 device keeps it. `None`: that device presents by itself, for as long as it lives.
pub(crate) type PresentDeviceSlot = Arc<OnceLock<Option<Arc<PresentDevice>>>>;

/// The slot for a new D3D12 device.
pub(crate) fn slot(vendor_id: u32, is_software: bool) -> PresentDeviceSlot {
    let wanted = !*GAVE_UP.lock().unwrap_or_else(|e| e.into_inner())
        && match rune_core::env::var(ENV).as_deref() {
            Some("0") => false,
            Some(_) => true,
            None => vendor_id == AMD && !is_software,
        };
    Arc::new(if wanted { OnceLock::new() } else { OnceLock::from(None) })
}

fn present_device(
    slot: &PresentDeviceSlot,
    sync: &Weak<Dx12SyncState>,
    luid: LUID,
) -> Option<Arc<PresentDevice>> {
    let made = slot.get_or_init(|| {
        PresentDevice::new(sync, luid)
            .inspect_err(|why| eprintln!("rune-gpu: D3D12 presents, for D3D11 can't: {why}"))
            .ok()
    });
    made.clone()
}

/// Makes the D3D11 device for a new D3D12 device on a thread of its own. It takes some 30 ms, and
/// the window's thread would otherwise spend them in its first `configure`.
pub(crate) fn prepare(sync: &Arc<Dx12SyncState>, luid: LUID) {
    if sync.d3d11.get().is_none() {
        let (slot, sync) = (Arc::clone(&sync.d3d11), Arc::downgrade(sync));
        let make = move || drop(present_device(&slot, &sync, luid));
        std::thread::Builder::new().name("d3d11-present".into()).spawn(make).ok();
    }
}

impl PresentDevice {
    /// Holds the D3D12 device only while it makes the fences: a new one is refused as long as
    /// anything holds a lost one.
    fn new(sync: &Weak<Dx12SyncState>, luid: LUID) -> Result<Arc<Self>, String> {
        let protect = rune_core::env::var(ENV).as_deref() != Some("unprotected");
        let d3d11 = create_d3d11_device_for_luid(luid, false, protect)?;
        let protection = d3d11.device.cast::<ID3D11Multithread>();
        // SAFETY: a live device. The call returns what was set before it.
        if !protection.is_ok_and(|p| unsafe { p.SetMultithreadProtected(true) }) {
            return Err("no multithread protection".into());
        }
        let event = WinEvent::new().map_err(|e| e.to_string())?;
        let sync = sync.upgrade().ok_or("the D3D12 device is gone")?;
        let d3d12 = sync.device.cast::<ID3D12Device5>().map_err(|e| format!("{e:?}"))?;
        let drawn = create_shared_fence(&sync.device, &d3d11.device5)?;
        let copied = create_shared_fence(&sync.device, &d3d11.device5)?;
        // SAFETY: a live fence and event. The loss of the D3D12 device sets its fences to this.
        unsafe { copied.d3d12.SetEventOnCompletion(u64::MAX, event.raw()) }
            .map_err(|e| format!("D3D12 removal event: {e:?}"))?;
        // SAFETY: a live device, and an event that outlives the registration (`Drop`).
        let cookie = unsafe { register_removed_event(&d3d11.device5, event.raw()) }
            .map_err(|e| format!("D3D11 removal event: {e:?}"))?;
        let removal = Arc::new(Removal { event, closing: AtomicBool::new(false) });
        let present = Arc::new(Self {
            d3d11, d3d12, drawn, copied, turn: Mutex::new(0), removal: Arc::clone(&removal), cookie,
        });
        let sync = Arc::downgrade(&sync);
        std::thread::Builder::new()
            .name("d3d11-removed".into())
            .stack_size(128 * 1024)
            .spawn(move || watch(&removal, &sync))
            .map_err(|e| format!("removal thread: {e}"))?;
        Ok(present)
    }

    /// Whether what D3D12 finished behind a wait for a copy was really copied. The fence of a lost
    /// device reads as its maximum, which lets every wait through.
    pub(crate) fn is_well(&self) -> bool {
        // SAFETY: status queries on a live fence and device.
        unsafe {
            self.copied.d3d12.GetCompletedValue() != u64::MAX
                && self.d3d11.device.GetDeviceRemovedReason().is_ok()
        }
    }

    /// D3D11 has failed: removes the D3D12 device, which ends all its work and waits, unreported.
    /// A loss that began with D3D12 doesn't count against D3D11 once it has proven itself.
    pub(crate) fn fail(&self, why: &str) -> HResult {
        let mut gave_up = GAVE_UP.lock().unwrap_or_else(|e| e.into_inner());
        let d3d12 = self.d3d12.cast::<ID3D12Device>();
        // SAFETY: a status query on a live device.
        let healthy = d3d12.is_ok_and(|d| unsafe { d.GetDeviceRemovedReason() }.is_ok());
        if (healthy || *self.turn.lock().unwrap_or_else(|e| e.into_inner()) < PROVEN)
            && !std::mem::replace(&mut *gave_up, true)
        {
            eprintln!("rune-gpu: presenting through D3D11 failed, D3D12 presents from now on: {why}");
        }
        // SAFETY: a live device. It has no effect on one that is already removed.
        unsafe { self.d3d12.RemoveDevice() };
        DEVICE_REMOVED
    }
}

impl Drop for PresentDevice {
    fn drop(&mut self) {
        self.removal.closing.store(true, Ordering::Release);
        // SAFETY: the device is live and the cookie its own; the thread holds the event.
        unsafe {
            unregister_removed_event(&self.d3d11.device5, self.cookie);
            SetEvent(self.removal.event.raw());
        }
    }
}

/// Waits for either device to be lost. In a window at rest nothing else would notice, and D3D12
/// would wait for ever for the copy it was promised.
fn watch(removal: &Removal, sync: &Weak<Dx12SyncState>) {
    // SAFETY: the event is live.
    unsafe { WaitForSingleObject(removal.event.raw(), INFINITE) };
    if removal.closing.load(Ordering::Acquire) {
        return;
    }
    if rune_core::env::var(ENV).is_some_and(|v| v.starts_with("max:")) {
        std::thread::sleep(Duration::from_millis(100));
    }
    if let Some(sync) = sync.upgrade() {
        // Waits for the slot, if the device was lost while it was still being made.
        sync.d3d11.get_or_init(|| None);
        tell_device_lost(sync, "it, or the D3D11 device that presents for it, was removed".into());
    }
}

/// `ID3D11Device4::RegisterDeviceRemovedEvent`, which Rune's bindings leave out.
unsafe fn register_removed_event(device: &ID3D11Device5, event: HANDLE) -> ComResult<u32> {
    type Register = unsafe extern "system" fn(*mut c_void, HANDLE, *mut u32) -> HResult;
    let mut cookie = 0;
    // SAFETY: the method is the 66th of the interface.
    unsafe {
        let methods = *device.as_raw().cast::<*const Register>();
        (*methods.add(65))(device.as_raw(), event, &mut cookie).ok()?;
    }
    Ok(cookie)
}

/// `ID3D11Device4::UnregisterDeviceRemoved`.
unsafe fn unregister_removed_event(device: &ID3D11Device5, cookie: u32) {
    type Unregister = unsafe extern "system" fn(*mut c_void, u32);
    // SAFETY: the method is the 67th of the interface.
    unsafe {
        let methods = *device.as_raw().cast::<*const Unregister>();
        (*methods.add(66))(device.as_raw(), cookie);
    }
}

/// AMD counts a picture made by D3D12 and opened on D3D11 twice for the process. One count
/// survives both devices, so every resize adds another picture. Share it the other way round
/// instead. The same two fences order access to it.
fn picture_from_d3d11(
    d3d11: &D3d11Device,
    d3d12: &ID3D12Device,
    size: (u32, u32),
    format: DXGI_FORMAT,
) -> ComResult<SharedRenderTarget> {
    // DXGI_SHARED_RESOURCE_READ | DXGI_SHARED_RESOURCE_WRITE.
    const ACCESS: u32 = 0x8000_0001;
    let desc = D3D11_TEXTURE2D_DESC {
        Width: size.0,
        Height: size.1,
        MipLevels: 1,
        ArraySize: 1,
        Format: format,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: (D3D11_BIND_RENDER_TARGET | D3D11_BIND_SHADER_RESOURCE).0 as u32,
        CPUAccessFlags: 0,
        MiscFlags: (D3D11_RESOURCE_MISC_SHARED | D3D11_RESOURCE_MISC_SHARED_NTHANDLE).0 as u32,
    };
    // SAFETY: two live devices on the same adapter. Close the unnamed NT handle even if the
    // import fails. Each device then holds its own reference to the texture.
    unsafe {
        let mut texture = None;
        d3d11.device.CreateTexture2D(&desc, None, Some(&mut texture))?;
        let texture = texture.ok_or(HResult::E_POINTER)?;
        let handle = texture.cast::<IDXGIResource1>()?.CreateSharedHandle(None, ACCESS, None)?;
        let mut resource: Option<ID3D12Resource> = None;
        let opened = d3d12.OpenSharedHandle(handle, &mut resource);
        CloseHandle(handle);
        opened?;
        let resource = resource.ok_or(HResult::E_POINTER)?;
        let required = D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET
            | D3D12_RESOURCE_FLAG_ALLOW_SIMULTANEOUS_ACCESS;
        if !resource.GetDesc().Flags.contains(required) {
            return Err(HResult::E_FAIL);
        }
        Ok(SharedRenderTarget { d3d12: resource, d3d11: texture, size, format })
    }
}

/// The D3D11 half of a surface.
pub(super) struct D3d11Present {
    picture: Option<ID3D11Texture2D>,
    drawn: ID3D12Resource,
    turn: u64,
    /// The last present did not show its picture, so the next copies all of it.
    copy_all: bool,
    shown: u32,
    /// The failure to act out, and at which picture (`ENV`).
    breaks: Option<(String, u32)>,
    device: Arc<PresentDevice>,
}

impl D3d11Present {
    /// The presenter for a surface of this size, or `None` when D3D12 presents by itself. A
    /// failure has removed the D3D12 device.
    pub(super) fn for_surface(
        device: &Dx12Device,
        config: &types::SurfaceConfiguration,
    ) -> Result<Option<Self>, HResult> {
        let sync = Arc::downgrade(&device.sync);
        let Some(present) = present_device(&device.sync.d3d11, &sync, device.adapter_luid) else {
            return Ok(None);
        };
        // Typeless, so that sRGB and plain views both work, as they do on a back buffer.
        let size = (config.width, config.height);
        let format = map_texture_format_typeless(config.format);
        // A driver that can't import this format can still present the old way.
        let picture = picture_from_d3d11(&present.d3d11, &device.raw, size, format)
            .or_else(|_| create_shared_render_target(&device.raw, &present.d3d11.device1, size, format))
            .map_err(|why| present.fail(&why))?;
        let breaks = rune_core::env::var(ENV)
            .and_then(|v| v.split_once(':').and_then(|(how, n)| Some((how.into(), n.parse().ok()?))));
        Ok(Some(Self {
            picture: Some(picture.d3d11),
            drawn: picture.d3d12,
            turn: 0,
            copy_all: true,
            shown: 0,
            breaks,
            device: present,
        }))
    }

    /// Whether the present after `shown` pictures is to break this way.
    fn breaks(&self, how: &str) -> bool {
        self.breaks.as_ref().is_some_and(|(what, at)| what == how && *at == self.shown + 1)
    }

    pub(super) fn device(&self) -> &D3d11Device {
        &self.device.d3d11
    }

    /// What D3D12 draws into, in place of the back buffers.
    pub(super) fn picture(&self) -> &ID3D12Resource {
        &self.drawn
    }

    /// Whether the whole picture is to be copied, and so reported as changed.
    pub(super) fn copies_all(&self) -> bool {
        self.copy_all
    }

    /// Brings the current back buffer up to date, once D3D12 has drawn. `dirty` is what changed
    /// since the last present, or empty for everything.
    pub(super) fn copy(
        &mut self,
        queue: &ID3D12CommandQueue,
        swapchain: &IDXGISwapChain3,
        dirty: &[RECT],
    ) -> ComResult<()> {
        // A lost device's fence stays at its maximum: no turn may bring it down again.
        if self.breaks("fail") || !self.device.is_well() {
            return Err(DEVICE_REMOVED);
        }
        let picture = self.picture.as_ref().ok_or(HResult::E_POINTER)?;
        let PresentDevice { d3d11, drawn, copied, turn, .. } = &*self.device;
        let context = &d3d11.context;
        let mut turn = turn.lock().unwrap_or_else(|e| e.into_inner());
        *turn += 1;
        self.turn = *turn;
        // SAFETY: the queue, swap chain, fences and textures are live, and the caller holds this
        // surface's present lock, so no resize runs while the back buffer is referenced.
        unsafe {
            queue.Signal(&drawn.d3d12, self.turn)?;
            if self.breaks("max") {
                return Ok(());
            }
            let after = if self.breaks("lose") { u64::MAX - 1 } else { self.turn };
            context.Wait(&drawn.d3d11, after)?;
            let back: ID3D11Texture2D = swapchain.GetBuffer(0)?;
            if dirty.is_empty() {
                context.CopySubresourceRegion(&back, 0, 0, 0, 0, picture, 0, None);
            } else {
                for r in dirty {
                    let (left, top) = (r.left as u32, r.top as u32);
                    let (right, bottom) = (r.right as u32, r.bottom as u32);
                    let from = D3D11_BOX { left, top, front: 0, right, bottom, back: 1 };
                    context.CopySubresourceRegion(&back, 0, left, top, 0, picture, 0, Some(&from));
                }
            }
            context.Signal(&copied.d3d11, self.turn)
        }
    }

    /// After a present that worked: D3D12 waits for the copy before it touches the picture again.
    pub(super) fn presented(&mut self, queue: &ID3D12CommandQueue, hr: HResult) -> ComResult<()> {
        // SAFETY: the context, queue, fence and event are live.
        unsafe {
            // A present that showed nothing (a covered window) may not have sent the copy off.
            self.copy_all = hr.0 != 0;
            if self.copy_all {
                self.device.d3d11.context.Flush();
            }
            queue.Wait(&self.device.copied.d3d12, self.turn)?;
            if self.breaks("lose") {
                SetEvent(self.device.removal.event.raw());
            } else if self.breaks("max") {
                self.device.copied.d3d12.Signal(u64::MAX)?;
            }
        }
        self.shown = self.shown.saturating_add(1);
        Ok(())
    }

    /// Any call for this surface has failed (`PresentDevice::fail`).
    pub(super) fn fail(&self, why: &str) -> HResult {
        self.device.fail(why)
    }
}

impl Drop for D3d11Present {
    fn drop(&mut self) {
        self.picture = None;
        // SAFETY: the context is live. D3D11 frees the picture, and the back buffers of a swap
        // chain dropped before this, only when its commands are sent.
        unsafe { self.device.d3d11.context.Flush() };
    }
}
