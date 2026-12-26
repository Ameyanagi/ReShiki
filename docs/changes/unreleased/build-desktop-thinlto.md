---
section: Developer
issues: []
---

- [ReShiki](releasing.md) and [ReShiki Lite](development.md#build-reshiki-lite) use ThinLTO and optimization level 3 for runtime speed on Apple Silicon and on Linux and Windows (x64 and ARM64). Both packaging scripts default to two Cargo jobs on these targets to limit memory use.
