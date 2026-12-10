---
section: Developer
issues: []
---

- Add the live attach transport on macOS and Linux, still off by default: a ReShiki window started with `RESHIKI_ATTACH=1` listens on a socket only its user can reach, and `reshiki --mcp --attach` relays an MCP client to it after both sides prove they hold the window's key. One agent connects at a time; closing either end ends its access, and a crashed window's files are removed by the next window. Document calls wait for the user's consent, which the next release adds to the window.
