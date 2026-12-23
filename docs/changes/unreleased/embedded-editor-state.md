---
section: Changes
issues: [431]
---

- Browser hosts can list open tabs with `documents()`, save a specific tab
  and call `markSaved()` with its revision. An edit made during the save
  stays marked as unsaved. Both `mount()` and `embed()` support file names,
  tab notifications and host-provided Open and Save actions.
- Vite and webpack can bundle the default editor frame and its worker.
  A page can have one direct mount or multiple embedded editors.
  The custom element cancels obsolete loads and can reconnect after removal.
  A fatal error triggers `onCrash` or the element's `crash` event so the
  host can replace the frame or reload the page.
