---
section: Changes
issues: [1594]
---

- Scripts can draw attached electron arrows, lone pairs, partial charges,
  individual carbon labels and brackets. Use `reshiki --cli schema mechanism`
  for the full proposal or request `schema` with `{"name":"mechanism"}`
  over MCP. The `apply` tool also adds these to an existing drawing.
  The CLI's `compose` and `convert` commands can save a native `.rsk` file
  for further editing or a transition-state search.
