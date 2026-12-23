---
section: Changes
issues: [430]
---

- In the browser, choose **Print…** or **Print selection…** in **Export →
  Pages & printing**. ReShiki sends a PDF of the pages to the browser's
  print dialog. If the browser blocks printing, use **Export pages as PDF…**.
- The browser editor uses a worker to check and upgrade large `.rsk` files
  when opening them. On large saves, a worker compresses calculation data
  and encodes pictures. If a host calls `load()` again during an import,
  the newer drawing takes priority.
