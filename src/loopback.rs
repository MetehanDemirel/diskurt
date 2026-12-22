//! Per-process audio capture (Windows 10 2004+ process loopback): one app's sound (include), or
//! everything except diskurt (exclude), so viewers hear the game/video but not the voice chat.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use windows::core::{implement, Interface, Result as WinResult, HRESULT};
use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0};
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};
use windows::Win32::System::Threading::{CreateEventW, GetCurrentProcessId, SetEvent, WaitForSingleObject};

pub const RATE: u32 = 48_000;

/// PROPVARIANT holding a VT_BLOB, laid out by hand (24 bytes on x64). Never cleared with
/// PropVariantClear, because the blob points at our own stack data.
#[repr(C)]
struct BlobVariant {
    vt: u16,
    r1: u16,
    r2: u16,
    r3: u16,
    cb: u32,
    _pad: u32,
    data: *mut u8,
}
const VT_BLOB: u16 = 65;

#[implement(IActivateAudioInterfaceCompletionHandler)]
struct Done(HANDLE);

impl IActivateAudioInterfaceCompletionHandler_Impl for Done_Impl {
    fn ActivateCompleted(&self, _op: Option<&IActivateAudioInterfaceAsyncOperation>) -> WinResult<()> {
        unsafe { SetEvent(self.0) }
    }
}

/// Capture 48 kHz stereo f32 of everything except this process tree until `stop` is set.
/// `on_ready` runs once capture has really started. Blocks the calling thread.
pub fn capture_excluding_self(stop: Arc<AtomicBool>, on_ready: impl FnOnce(), on_data: impl FnMut(&[f32])) -> anyhow::Result<()> {
    capture_process(unsafe { GetCurrentProcessId() }, false, stop, on_ready, on_data)
}

/// Capture 48 kHz stereo f32 of one process tree (`include`) or of everything but it, until `stop`
/// is set. Include mode taps that app's own audio, before any router (Sonar, Voicemeeter…) mixes
/// it with other sound. Blocks the calling thread.
pub fn capture_process(pid: u32, include: bool, stop: Arc<AtomicBool>, on_ready: impl FnOnce(), mut on_data: impl FnMut(&[f32])) -> anyhow::Result<()> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let mut ready = Some(on_ready);
        let mut ready_dyn = move || {
            if let Some(f) = ready.take() {
                f();
            }
        };
        let r = run(pid, include, &stop, &mut ready_dyn, &mut on_data);
        CoUninitialize();
        r
    }
}

unsafe fn run(pid: u32, include: bool, stop: &AtomicBool, on_ready: &mut dyn FnMut(), on_data: &mut dyn FnMut(&[f32])) -> anyhow::Result<()> {
    let params = AUDIOCLIENT_ACTIVATION_PARAMS {
        ActivationType: AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK,
        Anonymous: AUDIOCLIENT_ACTIVATION_PARAMS_0 {
            ProcessLoopbackParams: AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS {
                TargetProcessId: pid,
                ProcessLoopbackMode: if include { PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE } else { PROCESS_LOOPBACK_MODE_EXCLUDE_TARGET_PROCESS_TREE },
            },
        },
    };
    let pv = BlobVariant { vt: VT_BLOB, r1: 0, r2: 0, r3: 0, cb: std::mem::size_of::<AUDIOCLIENT_ACTIVATION_PARAMS>() as u32, _pad: 0, data: &params as *const _ as *mut u8 };
    let done_ev = CreateEventW(None, false, false, None)?;
    let handler: IActivateAudioInterfaceCompletionHandler = Done(done_ev).into();
    let op = ActivateAudioInterfaceAsync(VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK, &IAudioClient::IID, Some(&pv as *const BlobVariant as *const windows_core::PROPVARIANT), &handler)?;
    if WaitForSingleObject(done_ev, 5000) != WAIT_OBJECT_0 {
        anyhow::bail!("process loopback activation timed out");
    }
    let mut hr = HRESULT(0);
    let mut unk = None;
    op.GetActivateResult(&mut hr, &mut unk)?;
    hr.ok()?;
    let client: IAudioClient = unk.ok_or_else(|| anyhow::anyhow!("no audio client"))?.cast()?;
    // process loopback has no mix format of its own; ask for what we want
    let fmt = WAVEFORMATEX {
        wFormatTag: 3, // WAVE_FORMAT_IEEE_FLOAT
        nChannels: 2,
        nSamplesPerSec: RATE,
        nAvgBytesPerSec: RATE * 8,
        nBlockAlign: 8,
        wBitsPerSample: 32,
        cbSize: 0,
    };
    client.Initialize(
        AUDCLNT_SHAREMODE_SHARED,
        AUDCLNT_STREAMFLAGS_LOOPBACK | AUDCLNT_STREAMFLAGS_EVENTCALLBACK | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM,
        200_000,
        0,
        &fmt,
        None,
    )?;
    let data_ev = CreateEventW(None, false, false, None)?;
    client.SetEventHandle(data_ev)?;
    let cap: IAudioCaptureClient = client.GetService()?;
    client.Start()?;
    on_ready();
    let mut silence = Vec::new();
    while !stop.load(Ordering::SeqCst) {
        WaitForSingleObject(data_ev, 100);
        loop {
            let n = cap.GetNextPacketSize()?;
            if n == 0 {
                break;
            }
            let mut data: *mut u8 = std::ptr::null_mut();
            let mut frames = 0u32;
            let mut flags = 0u32;
            cap.GetBuffer(&mut data, &mut frames, &mut flags, None, None)?;
            if flags & (AUDCLNT_BUFFERFLAGS_SILENT.0 as u32) != 0 || data.is_null() {
                silence.resize(frames as usize * 2, 0.0);
                on_data(&silence);
            } else {
                on_data(std::slice::from_raw_parts(data as *const f32, frames as usize * 2));
            }
            cap.ReleaseBuffer(frames)?;
        }
    }
    let _ = client.Stop();
    let _ = CloseHandle(data_ev);
    let _ = CloseHandle(done_ev);
    Ok(())
}
