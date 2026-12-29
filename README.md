# ReShiki

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="assets/branding/wordmark-dark.png">
  <img src="assets/branding/wordmark-light.png" alt="ReShiki Reaction Cycle logo" width="440">
</picture>

**Chemical drawing, reinvented.** Draw molecules, build reaction schemes and prepare publication figures on an editable canvas. Free for any use, including at work.

**ReShiki (リシキ)** means “REinvention of the wheel for drawing chemical structure.” _Shiki_ is 式, as in chemical equation.

[Download](https://github.com/Ameyanagi/ReShiki/releases/latest) · [User guide](https://reshiki.com/guide/first-molecule/) · [Release notes](https://reshiki.com/developer/changes-0.19/) · [Try it in your browser](https://reshiki.com/demo/)

[![Sponsor this work](website/public/badges/sponsor.svg)](https://github.com/sponsors/Ameyanagi)
[![Star on GitHub](website/public/badges/star.svg)](https://github.com/Ameyanagi/ReShiki)

[![Compare two orbital panels on the same drawing](website/public/manual/xtb-orbitals-frontier.webp)](https://reshiki.com/guide/calculation-orbitals/#homo-and-lumo-side-by-side)

## What's new in 0.19.0

Save a lab color scheme and drawing style, then reuse compound numbers across figures. Import metal complexes from SMILES or open 3D Studio to work with molecules and crystals. [Release notes and file compatibility](docs/changes-0.19.md#file-compatibility) · [Changes in 0.18.0](docs/changes-0.18.md)

## Install

Both editions run on macOS (Apple Silicon or Intel), Windows (x64 or ARM64) and Linux (x64 or ARM64).

- [Full ReShiki](https://github.com/Ameyanagi/ReShiki/releases/latest) includes 2D drawing, 3D Studio, xTB calculations and the optional [AI assistant](https://reshiki.com/guide/assistant-setup/).
- [ReShiki Lite](https://github.com/Ameyanagi/ReShiki/releases/latest#reshiki-lite-downloads) is a separate download for 2D drawing. Extract the archive and open the app. You can open saved models and results and continue in Full when you need to run a calculation.

See the [installation guide](https://reshiki.com/guide/install/) for each platform, Nightly builds and the [code signing policy](docs/code-signing-policy.md).

## Use from code

- **Python:** `uv add reshiki` ([Python package](docs/python.md)).
- **JavaScript:** `bun add @ameyanagi/reshiki` for the editor in WebAssembly ([npm package](packages/editor/README.md)), or `bun add @ameyanagi/reshiki-headless` for a converter without it ([npm package](packages/headless/README.md)). Add [`@ameyanagi/reshiki-xtb@next`](packages/xtb/README.md) for local browser calculations.
- **AI agents (experimental):** `reshiki --mcp` or `reshiki --cli` ([Connect AI agents](https://reshiki.com/guide/agents/)).

## Acknowledging ReShiki

A ReShiki citation is optional. Authors who want to credit the software can use this entry or the `ReShiki` entry in the [BibTeX file](docs/references/xtb.bib). Use the version you ran.

> ReShiki contributors. _ReShiki_, version 0.19.0 (2026). [Release archive](https://github.com/Ameyanagi/ReShiki/releases/tag/v0.19.0).

For calculated results, [cite the methods and models you used](https://reshiki.com/guide/calculation-citing/), including both OrbMol and xTB when they contributed to the same result.

## Contribute

ReShiki is written in Rust with Iced. Start with [Build and test](https://reshiki.com/developer/development/), then read the [documentation policy](docs/README.md) and the [contribution license agreement](CONTRIBUTING.md). Thanks to our [contributors](docs/contributors.md). [Report a problem](https://github.com/Ameyanagi/ReShiki/issues).

Original ReShiki code and documentation are dual-licensed under the [MIT License](LICENSE-MIT) or [Apache License 2.0](LICENSE-APACHE), at your option. Third-party code keeps its own license; see [LICENSE](LICENSE) and [NOTICE](NOTICE).
