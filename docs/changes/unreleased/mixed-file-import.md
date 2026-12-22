---
section: Changes
issues: [462]
---

- [Paste Office pictures back into ReShiki](clipboard.md#office-and-macos)
  to edit the drawings they contain. PowerPoint for Mac and LibreOffice
  Impress on Linux can return several figures at once. Ordinary pictures
  stay pictures, and one Undo removes the whole selection.
- Choose **Import into this tab…** in the command palette (or **File → Import
  into This Tab…** on macOS) to insert `.rsk` drawings together with CDX/CDXML,
  MOL/RXN, SMILES and picture files into the active drawing in one Undo step.
  Dropping a mixed batch of `.rsk` files with structures or pictures inserts
  them into the active tab and reports any skipped files. **Open…** and
  dropping only `.rsk` files continue to open separate tabs.
