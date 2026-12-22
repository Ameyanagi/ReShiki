# Publication pages

Open **View → Page setup…** or **Export → Page setup…**. Choose A4, A5,
US Letter, US Legal, a table-of-contents graphic or a custom size. Width, height and the four margins use
millimetres. Portrait/landscape and a 1–10 by 1–10 page grid are available.
Choosing a size or an orientation applies it at once, as one Undo step, and
leaves the panel open. A paper size changes only the size: margins and grid
values you typed stay typed until you apply them, and margins too wide for the
new size go back to their defaults. An orientation turns the width and height
as typed, or the applied size while either field holds a mistake. A
table-of-contents size makes one sheet with no margins, centered
on the drawing and clears typed margins and grid. **Custom** puts the cursor in **Width**. For typed sizes,
margins and the page grid, press Enter or **Apply page setup**; editing the
fields alone does not change the drawing. Print and **Export pages as PDF…**
use the applied pages, as the canvas shows them. Opening Page setup closes the
View strip.

The canvas shows sheets in the document’s light or dark canvas colors, with margin guides and page numbers. Page colors are also used when exporting or printing.
Atom selection markers shrink at page-fit zoom to keep small structures readable.
Page order runs left to right, then down. The page panel offers Previous/Next,
Fit page and Fit all pages. The ordinary Fit command still fits the artwork.
Opening a saved paged document fits the first page.

**ACS TOC graphic · 8.25 × 4.45 cm**, **RSC graphical abstract · 8 × 4 cm**
and **Elsevier graphical abstract · 13 × 5 cm** set a landscape sheet of that
size without margins: the sheet edge is the final crop. The canvas shows the
figure at the document's drawing scale inside it, and **Export pages as PDF…**
writes it at that printed size.

Changing paper size or page count leaves object positions and sizes intact.
**Center selection on page** moves complete connected molecules, integral groups
and selected captions/graphics to the center of that page's margins. With nothing
selected, **Center drawing on page** moves the full drawing. Centering is undoable
and preserves bond lengths, labels, stereo and object IDs.

**Export pages as PDF…** writes one vector PDF page per sheet, including empty
sheets, at the stored physical dimensions. It retains the JACS/ACS bond and font
scale. Marks beyond paper edges are clipped; the panel reports marks that cross
an edge or lie outside the sheets. Margins are guides, not clipping boundaries.
Page numbers, margin lines and the gray canvas do not print. Ordinary drawing
PDF/SVG/PNG exports and clipboard images remain cropped to the artwork.

Native documents have stored the optional layout since document version 12. ReShiki 0.9.0 reads document versions 1–16; drawings with embedded custom themes use version 16. Existing
version 1–11 documents open without pages. Save, recovery, Undo/Redo and chemistry
analysis/cleanup retain page settings. Removing pages restores an unbounded
canvas without deleting objects.

## Printing on macOS

Press **⌘P** or choose **Export → Print…**. The native dialog previews all
publication pages at **100%** scale and provides printer, paper, orientation,
page-range and PDF controls. Physical placement matches the page PDF. Printer
hardware may clip content near a paper edge; the drawing is not shifted to fit
that hardware margin. Changing the dialog's scale intentionally changes output
size and anchors the artwork to the top-left of the sheet.

**Export → Print selection…** prints only selected objects, centered within a
single sheet using the document's paper size and margins. Visible hydrogen and
stereo labels are retained. Without page settings, printing uses a centered A4
sheet. Drawings or selections too large for that sheet are rejected with guidance
to choose a larger paper or a page grid; printing never silently shrinks them.

Printing uses a frozen copy of the drawing and runs independently of the canvas.
You can keep editing while the dialog is open. Cancel adds no Undo step and
changes no drawing or saved page settings. Fields typed in Page setup and not
yet applied are not used: apply them first. If the drawing does not fit, Page
setup opens and keeps what you typed there. Finish an inline
text draft before printing to include the latest text; ⌘P commits that draft.
Use the dialog's PDF button to save the print result as a PDF.

## Printing in the browser

In the browser editor, press **⌘P** (macOS) or **Ctrl+P** (Windows/Linux), run
**Print…** from the command palette, or open **Export → Pages & printing** to
choose **Print…** or **Print selection…**. Printing uses the same frozen page
snapshot without modifying the drawing, selection or undo history, prepares the
page PDF in the browser render worker (with local fallback), and hands the PDF
to the browser's own print dialog through a temporary hidden `blob:` iframe.

Browsers do not report whether you completed or canceled the print dialog.
ReShiki shows `Opening browser print dialog…` during handoff and reports
`Browser print dialog requested` once the dialog has been requested, rather
than claiming print completion or cancellation. The hidden iframe is kept alive
until `afterprint`, a newer print request or a fallback timer so asynchronous
browser PDF viewers can finish printing.

If a browser disables built-in PDF viewing (`navigator.pdfViewerEnabled` is
false), ReShiki reports that it cannot print the PDF and directs you to
**Export pages as PDF…** instead. If a browser or host page policy (such as a
restrictive `frame-src` Content-Security-Policy) blocks the print iframe or
dialog, ReShiki reports the handoff failure; use **Export pages as PDF…** to
download the page PDF and print it externally.

## Validation

`tests/pages.rs` checks physical sizes, page ordering, native serialization,
legacy loading, invalid dimensions, selection centering, clipping warnings,
PDF page counts/media boxes and retention through chemistry operations.
App tests check explicit Apply/Cancel, dirty/recovery state, one-step Undo,
concurrent drawing edits, stale-file rejection and view-only page navigation.

Desktop checks on 2026-09-20 used an isolated app and document: set up two A4
pages, saved/reopened the layout, duplicated a molecule and Japanese caption,
centered only the duplicate on page 2, fitted the spread and exported both pages.
A subsequent landscape-only edit showed the unsaved indicator and edge warnings;
Undo restored the saved portrait layout. PDFKit reported two 595.2756 × 841.8898 pt pages, extracted the Japanese text
from each, and rendered the expected vector drawing on both sheets.

`tests/printing.rs` checks nonmutating print copies, default/custom paper,
selection isolation, preserved labels and indicator positions, oversize rejection
and physical PDF dimensions. App tests cover cancellation, failures, duplicate
jobs, stale results and Page setup drafts. On macOS, `tests/test_native_print.py`
compiles the production Rust AppKit/PDFKit renderer and verifies Save-to-PDF output for
portrait, landscape and custom sizes, 100% and 50% scales, page order and ranges.
It also rejects malformed requests before opening native UI.

Desktop print checks on 2026-09-20 opened the two-page A4 document with ⌘P,
changed drawing colors while the dialog stayed open, saved the original print
copy as PDF and cancelled a subsequent selection print. The corrected native
PDF has matching artwork bounds and 595.2756 × 841.8898 pt media boxes on both
pages; Japanese text remains extractable. A standalone bundle launched from
`/tmp` also printed only one of two ethanol molecules, retaining its OH label
on a single A4 page. Its bundled helper and chemistry worker were used. No
physical print job was submitted.

## Remaining work

Native printing is available on Windows and macOS. On Windows use Ctrl+P; Page setup previews the drawing, and the system print dialog selects the printer, pages and copies. Choose Microsoft Print to PDF for a local PDF. See the [Windows guide](windows.md). Browser printing hands the prepared page PDF to the browser's print dialog; browsers without built-in PDF viewing, environments that block the print iframe, and Linux desktop fall back to **Export pages as PDF…**. Physical printer output has not been
verified; desktop Save to PDF and cancellation have. Printer-specific printable-area
guides on the canvas, calibrated screen actual-size view, automatic pagination,
headers/footers and independent sizes for different sheets are not implemented.
Pages share a uniform paper size and margins. Molecular interchange formats do not preserve this page-layout metadata;
use the native document to retain it.
