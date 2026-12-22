---
section: Fixes
issues: [1700]
---

- `calc --esp` uses higher-order interpolation in low-density regions and
  evaluates every grid point directly above 0.3 bohr spacing. Surface colors
  use cubic samples between grid points where four samples are available.
