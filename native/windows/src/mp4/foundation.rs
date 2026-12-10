//! Optional Media Foundation entry points. Windows N can start the editor without either DLL.
use std::ffi::c_void;
use windows::{
    Win32::{
        Foundation::{E_POINTER, FreeLibrary, HMODULE},
        Media::MediaFoundation::*,
        System::{Com::*, LibraryLoader::*},
    },
    core::{HRESULT, Interface, PCSTR, PCWSTR, Result, s, w},
};

struct Library(HMODULE);
impl Library {
    fn open(name: PCWSTR) -> Result<Self> {
        // SAFETY: Both names are static, null-terminated and resolved only in System32.
        unsafe { LoadLibraryExW(name, None, LOAD_LIBRARY_SEARCH_SYSTEM32).map(Self) }
    }

    fn symbol(&self, name: PCSTR) -> Result<unsafe extern "system" fn() -> isize> {
        // SAFETY: The library remains loaded for the lifetime of its entry points.
        unsafe { GetProcAddress(self.0, name) }.ok_or_else(windows::core::Error::from_win32)
    }
}
impl Drop for Library {
    fn drop(&mut self) {
        unsafe {
            let _ = FreeLibrary(self.0);
        }
    }
}

struct Apartment;
impl Drop for Apartment {
    fn drop(&mut self) {
        // SAFETY: Paired with successful CoInitializeEx on this worker.
        unsafe { CoUninitialize() };
    }
}

type Object = *mut *mut c_void;
type Factory = unsafe extern "system" fn(Object) -> HRESULT;
type BufferFactory = unsafe extern "system" fn(u32, Object) -> HRESULT;
type SinkFactory = unsafe extern "system" fn(PCWSTR, *mut c_void, *mut c_void, Object) -> HRESULT;
type Startup = unsafe extern "system" fn(u32, u32) -> HRESULT;
type Shutdown = unsafe extern "system" fn() -> HRESULT;

pub(super) struct Foundation {
    media: Factory,
    sample: Factory,
    buffer: BufferFactory,
    sink: SinkFactory,
    shutdown: Shutdown,
    _readwrite: Library,
    _platform: Library,
    _apartment: Apartment,
}

impl Foundation {
    pub(super) fn start() -> Result<Self> {
        // SAFETY: Each entry point has its Windows SDK signature. Owned libraries
        // live through MFShutdown, including when initialization fails partway.
        unsafe {
            CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
            let apartment = Apartment;
            let platform = Library::open(w!("mfplat.dll"))?;
            let readwrite = Library::open(w!("mfreadwrite.dll"))?;
            type Address = unsafe extern "system" fn() -> isize;
            macro_rules! entry {
                ($library:ident, $name:literal, $signature:ty) => {
                    std::mem::transmute::<Address, $signature>($library.symbol(s!($name))?)
                };
            }
            let startup = entry!(platform, "MFStartup", Startup);
            let shutdown = entry!(platform, "MFShutdown", Shutdown);
            let media = entry!(platform, "MFCreateMediaType", Factory);
            let sample = entry!(platform, "MFCreateSample", Factory);
            let buffer = entry!(platform, "MFCreateMemoryBuffer", BufferFactory);
            let sink = entry!(readwrite, "MFCreateSinkWriterFromURL", SinkFactory);
            startup(MF_VERSION, MFSTARTUP_FULL).ok()?;
            Ok(Self {
                media,
                sample,
                buffer,
                sink,
                shutdown,
                _readwrite: readwrite,
                _platform: platform,
                _apartment: apartment,
            })
        }
    }
    pub(super) fn media_type(&self) -> Result<IMFMediaType> {
        object(|out| unsafe { (self.media)(out) })
    }
    pub(super) fn sample(&self) -> Result<IMFSample> {
        object(|out| unsafe { (self.sample)(out) })
    }
    pub(super) fn buffer(&self, size: u32) -> Result<IMFMediaBuffer> {
        object(|out| unsafe { (self.buffer)(size, out) })
    }
    pub(super) fn sink(&self, path: &windows::core::HSTRING) -> Result<IMFSinkWriter> {
        object(|out| unsafe {
            (self.sink)(
                PCWSTR(path.as_ptr()),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                out,
            )
        })
    }
}

fn object<T: Interface>(create: impl FnOnce(Object) -> HRESULT) -> Result<T> {
    let mut raw = std::ptr::null_mut();
    create(&mut raw).ok()?;
    if raw.is_null() {
        return Err(E_POINTER.into());
    }
    // SAFETY: The matching factory transferred one owned reference to the requested interface.
    Ok(unsafe { T::from_raw(raw) })
}

impl Drop for Foundation {
    fn drop(&mut self) {
        // SAFETY: All writer, sample and buffer objects have been released before this guard.
        unsafe {
            let _ = (self.shutdown)();
        }
    }
}
