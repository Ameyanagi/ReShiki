---
section: Fixes
issues: []
---

- Calculate neutral structures with an odd number of electrons, such as Au₁₃, using **Orb-v3 OMat**. Studio shows the charge, electron count and lowest multiplicity consistent with that count. OMat gives the same energy and forces regardless of spin. For an isolated molecule or cluster, choose **Use spin-aware OrbMol-v2** to include spin in the calculation. In a 2D drawing, select OMat explicitly to use it for a doublet.

  ![Neutral Au₁₃ with 1,027 electrons and a completed OMat single point](images/omat-neutral-clusters/actual-wide.png)

  [Previous result panel after the rejected request](images/omat-neutral-clusters/before-pre-worker-wide.png) · [Previous calculation setup](images/omat-neutral-clusters/before-parity-dark.png) · [Electron count and model choice](images/omat-neutral-clusters/parity-dark.png) · [Previous ion setup](images/omat-neutral-clusters/before-ion-compact.png) · [Why OMat is unavailable for an ion](images/omat-neutral-clusters/ion-compact.png)
