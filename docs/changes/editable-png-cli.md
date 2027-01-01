# Reading a drawing back from its exported PNG

Export ethanol from SMILES with `reshiki --cli convert --smiles CCO -o ethanol.png`, then read the result with `reshiki --cli convert ethanol.png --to smiles`. Each build reads its own export. Both produced a 737 × 352 picture at 1,200 dpi.

The first capture shows the command output on `28549c6ebf`. The second shows the integrated development build. The picture now carries enough information to recover the drawing. Use `--no-editable-drawing` for a picture without that data.

![Original CLI reports that its PNG contains no ReShiki drawing](../images/pr-reviews/stack-transfer/picture-before.png)

![Updated CLI reads the PNG and returns CCO](../images/pr-reviews/stack-transfer/picture-after.png)
