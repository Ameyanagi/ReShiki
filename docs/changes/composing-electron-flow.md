# Composing attached electron arrows

Run `reshiki --cli compose tests/fixtures/agent-api/sn2-mechanism.json -o sn2.svg --receipt`. Both builds read the same proposal. The first capture shows the original parser error on `28549c6ebf`. The second shows the receipt from the integrated development build.

The receipt measures the generated SVG. Standard error also warns about fragment chemistry and links that cannot be retained in SVG. To keep the arrow attachments editable, direct the output to a native `.rsk` drawing.

![Compose rejects the arrow attachment field named from](../images/pr-reviews/stack-reaction/compose-before.png)

![Compose returns a receipt for a 27,565-byte SVG](../images/pr-reviews/stack-reaction/compose-after.png)
