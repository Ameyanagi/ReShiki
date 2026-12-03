---
section: Developer
issues: []
---

- Add the app side of live MCP attach, still off by default. The first document call waits up to 60 seconds for the user's answer. A live edit lands as one Undo step named "Agent edit", or is refused before it changes anything: Busy with a growing `retry_after_ms` while a dialog or gesture owns input, or Stale, retryable unchanged when only the atom labels were refreshed. A retry with the same idempotency key returns the stored receipt, and results for a tab revoked mid-call are withheld.
