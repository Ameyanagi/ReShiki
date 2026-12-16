use super::*;
use std::mem::ManuallyDrop;
use windows::Win32::Graphics::Gdi::*;

#[derive(Clone, Default)]
pub(super) struct Drawing {
    pub document: Vec<u8>,
    pub png: Vec<u8>,
    pub emf: Vec<u8>,
    pub extent: SIZE,
}

pub(super) struct Medium(pub STGMEDIUM);
impl Drop for Medium {
    fn drop(&mut self) {
        unsafe {
            ReleaseStgMedium(&mut self.0);
        }
    }
}

struct PreviewBitmap {
    dc: HDC,
    bitmap: HBITMAP,
    previous: HGDIOBJ,
}
impl PreviewBitmap {
    fn new(image: &image::RgbaImage) -> CResult<Self> {
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: image.width() as i32,
                biHeight: -(image.height() as i32),
                biPlanes: 1,
                biBitCount: 32,
                ..Default::default()
            },
            ..Default::default()
        };
        // Own the memory DC and its selected DIB together, restoring selection
        // before deletion. AlphaBlend needs premultiplied BGRA source pixels.
        unsafe {
            let dc = CreateCompatibleDC(None);
            if dc.is_invalid() {
                return Err(Error::from_win32());
            }
            let mut pixels = std::ptr::null_mut();
            let bitmap = match CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut pixels, None, 0) {
                Ok(bitmap) => bitmap,
                Err(error) => {
                    let _ = DeleteDC(dc);
                    return Err(error);
                }
            };
            let previous = SelectObject(dc, bitmap);
            let output = std::slice::from_raw_parts_mut(pixels.cast::<u8>(), image.as_raw().len());
            for (source, target) in image.pixels().zip(output.as_chunks_mut::<4>().0.iter_mut()) {
                for (destination, channel) in [2, 1, 0].into_iter().enumerate() {
                    target[destination] =
                        ((u32::from(source[channel]) * u32::from(source[3]) + 127) / 255) as u8;
                }
                target[3] = source[3];
            }
            Ok(Self {
                dc,
                bitmap,
                previous,
            })
        }
    }
}
impl Drop for PreviewBitmap {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.previous);
            let _ = DeleteObject(self.bitmap);
            let _ = DeleteDC(self.dc);
        }
    }
}

pub(super) fn format_etc(id: u32, medium: TYMED) -> FORMATETC {
    FORMATETC {
        cfFormat: id as u16,
        ptd: std::ptr::null_mut(),
        dwAspect: DVASPECT_CONTENT.0,
        lindex: -1,
        tymed: medium.0 as u32,
    }
}
pub(super) fn global(bytes: &[u8]) -> CResult<STGMEDIUM> {
    let memory = clipboard::Memory::new(bytes).map_err(error)?;
    let result = STGMEDIUM {
        tymed: TYMED_HGLOBAL.0 as u32,
        u: STGMEDIUM_0 { hGlobal: memory.0 },
        pUnkForRelease: ManuallyDrop::new(None),
    };
    std::mem::forget(memory);
    Ok(result)
}

const OBJECT_DESCRIPTOR_HEADER_SIZE: usize = 52;
// The clipboard header uses the Win32 field layout on both x64 and ARM64.
const _: [(); OBJECT_DESCRIPTOR_HEADER_SIZE] = [(); std::mem::size_of::<OBJECTDESCRIPTOR>()];
const _: [(); 16] = [(); std::mem::size_of::<GUID>()];

fn descriptor_header_bytes(descriptor: &OBJECTDESCRIPTOR) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(OBJECT_DESCRIPTOR_HEADER_SIZE);
    bytes.extend_from_slice(&descriptor.cbSize.to_le_bytes());
    // COM GUIDs store the first three integer fields in little-endian order,
    // followed by data4 unchanged; neither whole-u128 byte order matches this.
    bytes.extend_from_slice(&descriptor.clsid.data1.to_le_bytes());
    bytes.extend_from_slice(&descriptor.clsid.data2.to_le_bytes());
    bytes.extend_from_slice(&descriptor.clsid.data3.to_le_bytes());
    bytes.extend_from_slice(&descriptor.clsid.data4);
    bytes.extend_from_slice(&descriptor.dwDrawAspect.to_le_bytes());
    bytes.extend_from_slice(&descriptor.sizel.cx.to_le_bytes());
    bytes.extend_from_slice(&descriptor.sizel.cy.to_le_bytes());
    bytes.extend_from_slice(&descriptor.pointl.x.to_le_bytes());
    bytes.extend_from_slice(&descriptor.pointl.y.to_le_bytes());
    bytes.extend_from_slice(&descriptor.dwStatus.to_le_bytes());
    bytes.extend_from_slice(&descriptor.dwFullUserTypeName.to_le_bytes());
    bytes.extend_from_slice(&descriptor.dwSrcOfCopy.to_le_bytes());
    bytes
}

fn write_stream(storage: &IStorage, name: PCWSTR, bytes: &[u8]) -> CResult<()> {
    unsafe {
        let stream = storage.CreateStream(
            name,
            STGM_CREATE | STGM_READWRITE | STGM_SHARE_EXCLUSIVE,
            0,
            0,
        )?;
        let mut written = 0;
        stream
            .Write(
                bytes.as_ptr().cast(),
                bytes.len() as u32,
                Some(&mut written),
            )
            .ok()?;
        if written as usize != bytes.len() {
            return Err(error("Incomplete Office drawing write"));
        }
        stream.Commit(STGC_DEFAULT)?;
    }
    Ok(())
}
fn read_stream(storage: &IStorage, name: PCWSTR) -> CResult<Vec<u8>> {
    unsafe {
        let stream = storage.OpenStream(name, None, STGM_READ | STGM_SHARE_EXCLUSIVE, 0)?;
        let mut stat = STATSTG::default();
        stream.Stat(&mut stat, STATFLAG_NONAME)?;
        if stat.cbSize == 0 || stat.cbSize > LIMIT as u64 {
            return Err(error("Invalid Office drawing size"));
        }
        let mut bytes = vec![0; stat.cbSize as usize];
        let mut read = 0;
        stream
            .Read(
                bytes.as_mut_ptr().cast(),
                bytes.len() as u32,
                Some(&mut read),
            )
            .ok()?;
        if read as usize != bytes.len() {
            return Err(error("Truncated Office drawing"));
        }
        Ok(bytes)
    }
}

pub(super) fn emf_frame_points(prefix: &[u8]) -> Option<[f32; 2]> {
    let word = |i: usize| Some(u32::from_le_bytes(prefix.get(i..i + 4)?.try_into().ok()?));
    if word(0)? != 1 || word(4)? < 88 || word(40)? != 0x464d4520 {
        return None;
    }
    // ReShiki writes an origin of zero, in 0.01 mm units. Match the native
    // recorder's 0.1–2880 point limit and ignore foreign frame conventions.
    let frame = [word(32)?, word(36)?];
    (word(24)? == 0 && word(28)? == 0 && frame.iter().all(|v| (4..=101_600).contains(v)))
        .then(|| frame.map(|v| v as f32 * 72. / 2540.))
}

fn metafile_medium(emf: &[u8]) -> CResult<STGMEDIUM> {
    if !(88..=LIMIT).contains(&emf.len()) {
        return Err(error("Invalid Office vector preview size"));
    }
    // SAFETY: GDI copies this bounded buffer, and the medium owns the result.
    let handle = unsafe { SetEnhMetaFileBits(emf) };
    if handle.is_invalid() {
        return Err(error("Invalid Office vector preview"));
    }
    Ok(STGMEDIUM {
        tymed: TYMED_ENHMF.0 as u32,
        u: STGMEDIUM_0 {
            hEnhMetaFile: handle,
        },
        pUnkForRelease: ManuallyDrop::new(None),
    })
}

pub(crate) fn wmf(emf: &[u8]) -> CResult<Vec<u8>> {
    let _apartment = Apartment::new()?;
    let source = Medium(metafile_medium(emf)?);
    // SAFETY: source is TYMED_ENHMF and outlives all GDI calls.
    let handle = unsafe { source.0.u.hEnhMetaFile };
    let mut header = ENHMETAHEADER::default();
    let header_size = std::mem::size_of::<ENHMETAHEADER>() as u32;
    // SAFETY: the writable output is exactly the supplied size.
    if unsafe { GetEnhMetaFileHeader(handle, header_size, Some(&mut header)) } == 0 {
        return Err(error("Missing Office metafile frame"));
    }
    let frame = header.rclFrame;
    let width = i64::from(frame.right) - i64::from(frame.left);
    let height = i64::from(frame.bottom) - i64::from(frame.top);
    if width <= 0 || height <= 0 {
        return Err(error("Invalid Office metafile frame"));
    }
    // MS-WMF 2.3.2.3. Keep EMF's 0.01 mm units unless the placeable
    // header's signed 16-bit bounding box needs a lower resolution.
    let inch = (i64::from(i16::MAX) * 2540 / width.max(height)).min(2540);
    if inch == 0 {
        return Err(error("Office metafile frame too large for WMF"));
    }
    let units = |n: i64| ((n * inch + 1270) / 2540).max(1) as u16;
    let words = [
        0xcdd7,
        0x9ac6,
        0,
        0,
        0,
        units(width),
        units(height),
        inch as u16,
        0,
        0,
    ];
    let checksum = words.iter().fold(0u16, |sum, word| sum ^ word);
    let mut bytes: Vec<_> = words
        .into_iter()
        .chain([checksum])
        .flat_map(u16::to_le_bytes)
        .collect();
    let offset = bytes.len();
    // SAFETY: use the same live reference DC for both requests and release
    // it on this thread. The second call receives exactly the queried space.
    unsafe {
        let dc = GetDC(None);
        if dc.is_invalid() {
            return Err(Error::from_win32());
        }
        let size = GetWinMetaFileBits(handle, None, MM_ANISOTROPIC.0, dc) as usize;
        if size == 0 || size > LIMIT - offset {
            ReleaseDC(None, dc);
            return Err(error("Office WMF preview is empty or exceeds 64 MB"));
        }
        bytes.resize(offset + size, 0);
        let written = GetWinMetaFileBits(handle, Some(&mut bytes[offset..]), MM_ANISOTROPIC.0, dc);
        ReleaseDC(None, dc);
        if written as usize != size {
            return Err(error("Incomplete Office WMF preview"));
        }
    }
    Ok(bytes)
}

impl Drawing {
    /// The editor may change only the saved view. Office must acknowledge
    /// those exact bytes even when its cached pictures are still current.
    pub(super) fn apply_save(
        &mut self,
        bytes: &[u8],
        preview: Option<crate::OfficePreview>,
    ) -> std::result::Result<bool, String> {
        if let Some(preview) = preview {
            *self = Self::new(bytes.to_vec(), preview.png, Some(preview.metafile))
                .map_err(|e| e.to_string())?;
        } else if self.document == bytes {
            return Ok(false);
        } else {
            if bytes.is_empty() || bytes.len() + self.png.len() > LIMIT {
                return Err("Office drawing exceeds 64 MB".into());
            }
            self.document = bytes.to_vec();
        }
        Ok(true)
    }

    pub fn new(document: Vec<u8>, png: Vec<u8>, metafile: Option<Vec<u8>>) -> CResult<Self> {
        if document.is_empty() || document.len() + png.len() > LIMIT {
            return Err(error("Office drawing exceeds 64 MB"));
        }
        let _: serde_json::Value = serde_json::from_slice(&document).map_err(error)?;
        let image = clipboard::bitmap(&png).map_err(error)?;
        if image.as_raw().len() > LIMIT {
            return Err(error("Office preview exceeds 64 MB"));
        }
        let (width, height) = (image.width() as i32, image.height() as i32);
        let dimensions = png::Decoder::new(std::io::Cursor::new(&png))
            .read_info()
            .map_err(error)?
            .info()
            .pixel_dims;
        let (xppu, yppu) = dimensions
            .filter(|d| d.unit == png::Unit::Meter)
            .map(|d| (d.xppu.max(1), d.yppu.max(1)))
            .unwrap_or((3780, 3780));
        let extent = SIZE {
            cx: (i64::from(width) * 100_000 / i64::from(xppu)).clamp(1, i64::from(i32::MAX)) as i32,
            cy: (i64::from(height) * 100_000 / i64::from(yppu)).clamp(1, i64::from(i32::MAX))
                as i32,
        };
        if let Some(emf) = metafile {
            drop(Medium(metafile_medium(&emf)?));
            return Ok(Self {
                document,
                png,
                emf,
                extent,
            });
        }
        let source = PreviewBitmap::new(&image)?;
        let frame = RECT {
            left: 0,
            top: 0,
            right: extent.cx,
            bottom: extent.cy,
        };
        let emf = unsafe {
            let dc = CreateEnhMetaFileW(None, PCWSTR::null(), Some(&frame), PCWSTR::null());
            if dc.is_invalid() {
                return Err(Error::from_win32());
            }
            // The source is a 1200-dpi image, while the metafile DC uses screen
            // pixels. Map the whole source into the physical HIMETRIC frame.
            let viewport = SIZE {
                cx: ((i64::from(extent.cx) * i64::from(GetDeviceCaps(dc, HORZRES)))
                    / i64::from(GetDeviceCaps(dc, HORZSIZE).max(1) * 100))
                .max(1) as i32,
                cy: ((i64::from(extent.cy) * i64::from(GetDeviceCaps(dc, VERTRES)))
                    / i64::from(GetDeviceCaps(dc, VERTSIZE).max(1) * 100))
                .max(1) as i32,
            };
            SetMapMode(dc, MM_ANISOTROPIC);
            let _ = SetWindowExtEx(dc, width, height, None);
            let _ = SetViewportExtEx(dc, viewport.cx, viewport.cy, None);
            let painted = AlphaBlend(
                dc,
                0,
                0,
                width,
                height,
                source.dc,
                0,
                0,
                width,
                height,
                BLENDFUNCTION {
                    BlendOp: AC_SRC_OVER as u8,
                    BlendFlags: 0,
                    SourceConstantAlpha: 255,
                    AlphaFormat: AC_SRC_ALPHA as u8,
                },
            )
            .as_bool();
            let emf = CloseEnhMetaFile(dc);
            if emf.is_invalid() {
                return Err(Error::from_win32());
            }
            let size = GetEnhMetaFileBits(emf, None);
            if !painted || size == 0 || size as usize > LIMIT {
                let _ = DeleteEnhMetaFile(emf);
                return Err(error("Could not render Office preview"));
            }
            let mut bytes = vec![0; size as usize];
            let written = GetEnhMetaFileBits(emf, Some(&mut bytes));
            let _ = DeleteEnhMetaFile(emf);
            if written != size {
                return Err(error("Incomplete Office preview"));
            }
            bytes
        };
        Ok(Self {
            document,
            png,
            emf,
            extent,
        })
    }
    pub fn load(storage: &IStorage) -> CResult<Self> {
        let document = read_stream(storage, w!("ReShiki.Drawing"))?;
        let png = read_stream(storage, w!("ReShiki.Preview"))?;
        let emf = match read_stream(storage, w!("ReShiki.Metafile")) {
            Ok(bytes) => Some(bytes),
            Err(error) if error.code() == STG_E_FILENOTFOUND => None,
            Err(error) => return Err(error),
        };
        Self::new(document, png, emf)
    }
    pub fn save(&self, storage: &IStorage) -> CResult<()> {
        trace("Save storage");
        write_stream(storage, w!("ReShiki.Drawing"), &self.document)?;
        write_stream(storage, w!("ReShiki.Preview"), &self.png)?;
        write_stream(storage, w!("ReShiki.Metafile"), &self.emf)?;
        unsafe {
            WriteClassStg(storage, &CLSID)?;
            WriteFmtUserTypeStg(
                storage,
                clipboard::format("dev.reshiki.drawing").map_err(error)? as u16,
                w!("ReShiki drawing"),
            )?;
            let cache: IOleCache = CreateDataCache(None, &CLSID)?;
            let persistence: IPersistStorage = cache.cast()?;
            persistence.InitNew(storage)?;
            let format = format_etc(14, TYMED_ENHMF);
            cache.Cache(&format, ADVF_PRIMEFIRST.0 as u32)?;
            let medium = Medium(self.metafile()?);
            cache.SetData(&format, &medium.0, false)?;
            persistence.Save(storage, true)?;
            persistence.SaveCompleted(None)?;
        }
        Ok(())
    }
    pub fn storage(&self) -> CResult<IStorage> {
        unsafe {
            let bytes = CreateILockBytesOnHGlobal(None, true)?;
            let storage = StgCreateDocfileOnILockBytes(
                &bytes,
                STGM_CREATE | STGM_READWRITE | STGM_SHARE_EXCLUSIVE,
                0,
            )?;
            self.save(&storage)?;
            Ok(storage)
        }
    }
    pub fn metafile(&self) -> CResult<STGMEDIUM> {
        metafile_medium(&self.emf)
    }
    pub fn descriptor(&self) -> CResult<STGMEDIUM> {
        let label: Vec<_> = "ReShiki drawing".encode_utf16().chain(Some(0)).collect();
        let header_size = OBJECT_DESCRIPTOR_HEADER_SIZE;
        let descriptor = OBJECTDESCRIPTOR {
            cbSize: (header_size + label.len() * 2) as u32,
            clsid: CLSID,
            dwDrawAspect: DVASPECT_CONTENT.0,
            sizel: self.extent,
            pointl: POINTL::default(),
            dwStatus: OLEMISC_CANTLINKINSIDE.0 as u32,
            dwFullUserTypeName: header_size as u32,
            dwSrcOfCopy: header_size as u32,
        };
        let mut bytes = descriptor_header_bytes(&descriptor);
        bytes.extend(label.into_iter().flat_map(u16::to_le_bytes));
        global(&bytes)
    }
}

#[cfg(test)]
mod tests;
