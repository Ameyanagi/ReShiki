---
section: Developer
issues: []
---

- Add the request ticket protocol that carries live MCP attach calls to the app. A call that times out or is cancelled before the app takes it never lands an edit; once the app has taken it, the agent gets the edit's result, or an unconfirmed failure to retry with the same idempotency key.
