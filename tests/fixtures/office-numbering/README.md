# Embedded compound numbers

`two-figures.docx` is a synthetic Word package with two editable ReShiki objects. The first drawing labels ethanol **1**. The second labels ethanol **2** and ethylamine **1**. Applying a new series starting at 1 makes the ethanol numbers match and changes ethylamine to **2**.

The storages and offline previews were produced with ReShiki's Windows OLE writer on x64. The document uses inline VML shapes and internal relationships to those storages and their EMF previews. No Word automation or user documents were used.

`numbered-on-mac.bin` is the second embedded object extracted from a copy numbered on macOS with the first drawing as the reference. Its labels are ethylamine **2** and ethanol **1**. The Windows test opens the bytes using native structured storage and retrieves the cached display through the system data cache. The source file is the synthetic document above.

`two-figures.pptx` and `two-figures.xlsx` use the same two Windows objects. The first visible slide or worksheet is stored as part 2. The second is part 1. This tests publication order when a user moves a slide or worksheet. A new series starting at 11 should label ethanol **11** on both pages and ethylamine **12** on the second. Excel includes the VML fallback as well as the PNG preview. The synthetic files contain no macros or linked files.
