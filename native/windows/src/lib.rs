//! Safe entry points for the editor. Win32 ownership and pointer access stay in
//! this crate; clipboard data is bounded and validated before replacing it.
#![cfg(windows)]
#![deny(unsafe_op_in_unsafe_fn)]
#![cfg_attr(
    not(test),
    deny(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::unreachable,
        clippy::todo,
        clippy::unimplemented
    )
)]

pub mod accessibility;
mod clipboard;
pub mod credentials;
pub mod desktop;
mod metafile_worker;
pub mod mp4;
mod ole;
mod printing;
mod recovery;
mod stdio;
pub mod window;

pub use metafile_worker::{EMF_FILE_WORKER, EMF_IMPORT_WORKER, EMF_OFFICE_WORKER, PLAYBACK_LIMIT};
pub use stdio::{
    Protected, StdHandle, StdioError, disinherit_standard_handles, standard_handle_inheritable,
};

/// Recycle a recovery copy, or fail without a permanent-deletion fallback.
pub fn trash_recovery_draft(path: &std::path::Path) -> std::result::Result<(), String> {
    recovery::discard(path)
}

/// Prefer DX12 for automatic startup without replacing an existing backend value.
/// The caller preserves explicit ICED_BACKEND preferences before calling this.
pub fn prefer_direct3d_backend() {
    if std::env::var_os("WGPU_BACKEND").is_none() {
        // SAFETY: Rust documents set_var as always safe on Windows, including
        // in multithreaded programs. This crate is compiled only on Windows.
        unsafe { std::env::set_var("WGPU_BACKEND", "dx12") };
    }
}

/// Select Iced's CPU renderer for this process when startup finds no GPU.
/// The caller preserves any explicit ICED_BACKEND override.
pub fn use_software_renderer() {
    // SAFETY: Rust documents set_var as always safe on Windows, including in
    // multithreaded programs. This crate is compiled only on Windows.
    unsafe { std::env::set_var("ICED_BACKEND", "tiny-skia") };
}

/// Enable editable Office clipboard objects for the application executable.
pub fn enable_office_embedding() {
    ole::enable();
}

/// Invalidate the previous Office acknowledgement before writing an edit.
pub fn prepare_office_save(path: &std::path::Path) {
    ole::prepare_save(path);
}

/// Wait for the Office container to accept the exact saved drawing.
/// Call on a worker thread, never on the editor event loop.
pub fn wait_for_office_save(
    path: &std::path::Path,
    bytes: &[u8],
) -> std::result::Result<(), String> {
    ole::wait_for_save(path, bytes)
}

/// Compare the last and newly saved drawings using the recorded frame in
/// points. Return None to keep the current presentation and host extent.
pub type OfficeRenderer =
    fn(&[u8], &[u8], Option<[f32; 2]>) -> std::result::Result<Option<OfficePreview>, String>;

/// Run the out-of-process OLE server on its main STA thread.
pub fn run_office_server(render: OfficeRenderer) -> std::result::Result<(), String> {
    ole::run(render).map_err(|error| error.to_string())
}

pub struct OfficePreview {
    pub png: Vec<u8>,
    pub metafile: Vec<u8>,
}

/// Convert a freshly rendered OfficePreview metafile to a placeable WMF
/// for Word. Call on a fresh worker thread or STA. Never pass imported bytes.
pub fn office_wmf(metafile: &[u8]) -> std::result::Result<Vec<u8>, String> {
    ole::storage::wmf(metafile).map_err(|error| error.to_string())
}

/// Record vector paths and outlined text as EMF+ dual, preserving any background
/// supplied by the snapshot, with display-independent physical and logical
/// resolution. Used by Office's OLE cache.
pub fn metafile(snapshot: &[u8]) -> std::result::Result<Vec<u8>, String> {
    printing::office_metafile(snapshot).map_err(|e| e.to_string())
}

/// Record a figure file with display-independent physical and logical resolution.
pub fn file_metafile(snapshot: &[u8]) -> std::result::Result<Vec<u8>, String> {
    printing::metafile(snapshot).map_err(|e| e.to_string())
}

/// Entry point before any editor/window initialization in the worker process.
pub fn emf_worker(mode: &str) -> std::result::Result<(), String> {
    metafile_worker::run(mode).map_err(|error| error.to_string())
}

/// Export retained original vector pictures in a bounded playback process.
pub fn isolated_metafile(snapshot: &[u8], file: bool) -> std::result::Result<Vec<u8>, String> {
    metafile_worker::record(snapshot, file).map_err(|error| error.to_string())
}

/// Direct playback for Windows format tests. The editor uses `emf_worker`.
#[doc(hidden)]
pub fn emf_preview(bytes: &[u8]) -> std::result::Result<Vec<u8>, String> {
    printing::import_metafile(bytes).map_err(|error| error.to_string())
}

use windows::{
    Win32::{Foundation::*, UI::WindowsAndMessaging::*},
    core::w,
};
type Result<T> = anyhow::Result<T>;

struct Owner(HWND);
impl Owner {
    fn new() -> Result<Self> {
        // SAFETY: STATIC is an OS-registered class; all string pointers are
        // static and the window is created and destroyed on this same thread.
        Ok(Self(unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                w!("STATIC"),
                w!("ReShiki"),
                WINDOW_STYLE::default(),
                0,
                0,
                0,
                0,
                None,
                None,
                None,
                None,
            )?
        }))
    }
}
impl Drop for Owner {
    fn drop(&mut self) {
        // SAFETY: uniquely owned window on its creating thread.
        unsafe {
            let _ = DestroyWindow(self.0);
        }
    }
}

/// Read/write native clipboard data using the editor's bounded JSON protocol.
pub fn clipboard(request: &[u8]) -> std::result::Result<Vec<u8>, String> {
    clipboard::invoke(request).map_err(|e| e.to_string())
}

/// Show the system print dialog, then print the immutable vector snapshot.
pub fn print(snapshot: &[u8], title: &str) -> std::result::Result<bool, String> {
    printing::show(snapshot, title).map_err(|e| e.to_string())
}

/// Render through the same Windows drawing pipeline used by the printer.
pub fn render(snapshot: &[u8], dpi: f32) -> std::result::Result<Vec<u8>, String> {
    printing::render(snapshot, dpi).map_err(|e| e.to_string())
}

/// Unknown/access-denied processes are treated as live to protect active drafts.
pub fn process_alive(pid: u32) -> bool {
    use windows::Win32::System::Threading::*;
    if pid == 0 {
        return false;
    }
    // SAFETY: read-only query, owned handle closed on every successful path.
    unsafe {
        match OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) {
            Ok(handle) => {
                let mut code = 0;
                let result = GetExitCodeProcess(handle, &mut code);
                let _ = CloseHandle(handle);
                result.is_err() || code == STILL_ACTIVE.0 as u32
            }
            Err(error) => {
                error.code() != windows::core::HRESULT::from_win32(ERROR_INVALID_PARAMETER.0)
            }
        }
    }
}
