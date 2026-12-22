# Mac Office picture selections

These are clipboard representations from temporary Word and PowerPoint 16.118
documents on macOS. The only artwork is ReShiki’s built-in free-base porphine
template. The source has 24 atoms and 28 bonds.

I copied the drawing as a picture, pasted it into each application and saved
and reopened the documents. I then copied the picture back from each document.
The files contain the bytes supplied by Office.

| File | Pasteboard type | Content |
| --- | --- | --- |
| `porphine.pdf` | `com.adobe.pdf` | The same single-picture PDF returned by both applications |
| `word.gvml` | `com.microsoft.Art--GVML-ClipFormat` | One picture in Word |
| `powerpoint.gvml` | `com.microsoft.Art--GVML-ClipFormat` | One picture in PowerPoint |
| `powerpoint-three.gvml` | `com.microsoft.Art--GVML-ClipFormat` | Three PowerPoint pictures in a single selection |

Each package has a single EMF part containing the original PDF. The third
selection refers to it three times. All three frames have equal sizes. In
order, their top-left coordinates in EMUs are (5492750, 2825750), (8178295,
2978150) and (10863840, 1882515). The clipboard bytes of the three-picture
selection were identical before and after reopening the presentation.
