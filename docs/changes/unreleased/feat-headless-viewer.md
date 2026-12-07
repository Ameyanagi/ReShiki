---
section: Developer
issues: [1598]
---

- `@ameyanagi/reshiki-headless/viewer` defines `<reshiki-viewer>`, an element that shows a scene's orbitals on a web page. Readers turn the model with a drag, one finger or the arrow keys, zoom with a pinch, Ctrl/⌘ and the wheel, or buttons, and on a reaction path scrub or play the frames. Attributes pick the file, orbitals, isovalue, frame, rotation, theme and controls; a `change` event reports the view. Tab and Escape never keep focus in it, and playback is not offered under reduced motion.
