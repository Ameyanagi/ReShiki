//! One-pixel underlays for the classic GDI half of our Office recordings.
//! At small display sizes a geometric pen can lose entire bond strokes.
//! Leave the original stroke on top for larger displays and print.
use super::Snapshot;
use reshiki_metafile::{MAX_BYTES, MAX_RECORDS};
use windows::Win32::Graphics::Gdi::*;

fn word(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
}

fn record(bytes: &[u8]) -> Option<(&[u8], &[u8])> {
    bytes.split_at_checked(word(bytes, 4)? as usize)
}

pub(super) fn underlay(snapshot: &Snapshot, bytes: &[u8]) -> Option<Vec<u8>> {
    // Only native vector drawings with opaque, straight, continuous strokes.
    // Do not interpret the playback of embedded pictures as our own ink.
    for item in &snapshot.primitives {
        if item.kind != "path"
            || item.stroke.as_ref().is_some_and(|s| {
                s.color[3] != 255
                    || s.dashes.as_ref().is_some_and(|d| !d.is_empty())
                    || item
                        .commands
                        .iter()
                        .any(|c| !matches!(c.as_slice(), [0., _, _] | [1., _, _] | [4.]))
            })
        {
            return None;
        }
    }
    reshiki_metafile::validate(bytes).ok()?;
    let handles = u16::from_le_bytes(bytes.get(56..58)?.try_into().ok()?);
    let temp = u32::from(handles);
    let mut records = word(bytes, 52)? as usize;
    let mut length = bytes.len();
    let mut out = Vec::new();
    let mut copied = 0;
    let mut rest = bytes;
    while !rest.is_empty() {
        let (pen, next) = record(rest)?;
        rest = next;
        // Match only the recorder's solid geometric flat-cap, miter-join
        // pen, selected before a null brush and an open chain or closed
        // ring. The null brush keeps the polygon interior unpainted.
        if pen.len() != 56
            || word(pen, 0)? != EMR_EXTCREATEPEN.0
            || word(pen, 28)? != 0x12200
            || word(pen, 36)? != 0
        {
            continue;
        }
        let id = word(pen, 8)?;
        let color = word(pen, 40)?;
        let (select, next) = record(next)?;
        let (brush, next) = record(next)?;
        let (line, _) = record(next)?;
        let selected = |r: &[u8], handle| {
            r.len() == 12 && word(r, 0) == Some(EMR_SELECTOBJECT.0) && word(r, 8) == Some(handle)
        };
        if !selected(select, id)
            || !selected(brush, 0x8000_0005)
            || ![EMR_POLYLINE16.0, EMR_POLYGON16.0].contains(&word(line, 0)?)
        {
            continue;
        }

        // Reserve one new handle slot and reuse it for every line. Restore
        // the exact original pen before deleting ours. No DC state escapes.
        let create = [
            EMR_CREATEPEN.0,
            28,
            temp,
            0, // PS_COSMETIC | PS_SOLID
            1, // MS-EMF 2.2.19 requires a one-device-pixel cosmetic pen.
            0,
            color,
            EMR_SELECTOBJECT.0,
            12,
            temp,
        ];
        let delete = [EMR_DELETEOBJECT.0, 12, temp];
        length += 4 * (create.len() + delete.len()) + line.len() + select.len();
        records += 5;
        if length > MAX_BYTES || records > MAX_RECORDS {
            return None;
        }
        let at = bytes.len() - next.len();
        out.extend_from_slice(bytes.get(copied..at)?);
        out.extend(create.into_iter().flat_map(u32::to_le_bytes));
        out.extend_from_slice(line);
        out.extend_from_slice(select);
        out.extend(delete.into_iter().flat_map(u32::to_le_bytes));
        copied = at;
    }
    if copied == 0 {
        return None;
    }
    out.extend_from_slice(bytes.get(copied..)?);
    out.get_mut(48..52)?
        .copy_from_slice(&(length as u32).to_le_bytes());
    out.get_mut(52..56)?
        .copy_from_slice(&(records as u32).to_le_bytes());
    out.get_mut(56..58)?
        .copy_from_slice(&handles.checked_add(1)?.to_le_bytes());
    Some(out)
}
