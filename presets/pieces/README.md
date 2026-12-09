# ReShiki equipment pieces

A piece is one item of lab equipment: a flask, a condenser, a clamp, a hose. Built-in pieces and pieces you make share one file type, `.reshiki-piece`. The file holds data only: outlines, joints, holds, parameters, movable parts and liquid regions. It has no scripts, no formulas and no links to other files, so a piece someone emails you cannot run anything.

The format is a **preview** (`"format_version": 0`). ReShiki can check pieces now, and the built-in pieces can be placed in a drawing; placing your own pieces comes in a later release. Release builds that know only format 1 refuse format 0, so nothing written before the format is frozen is read wrongly later.

## Check a piece

```sh
reshiki --cli pieces check my-flask.reshiki-piece other.reshiki-piece
```

It prints one JSON line with a result per file, and exits 1 when any file fails. Each message names the field to fix, for example `Joint "top" is 3.2 mm from the outline. Place it on the rim of the opening.` [schema.json](schema.json) describes the structure for editors; the check adds the geometry the schema cannot express.

## Format

UTF-8 JSON, at most 1 MB. Lengths are millimetres, in the piece's own frame, with y pointing down (as in SVG). An unknown field is an error that names the field.

| Field                      | Meaning                                                                                                                                                  |
| -------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `format`, `format_version` | `"reshiki-piece"`, `0` (preview)                                                                                                                         |
| `id`, `revision`           | `namespace/name`, each 1–64 of `a–z 0–9 -`; `reshiki/` is for built-ins. Bump `revision` when you change a shared piece.                                 |
| `family`, `variant`        | Pieces that differ only in size share a family; `variant` holds the size fields, such as `{"volume_ml": "100"}`                                          |
| `names`, `keywords`        | `names.en` is required; other languages by tag, such as `ja`. Search covers every name and keyword.                                                      |
| `category`                 | `flask`, `schlenk`, `condenser`, `distillation`, `adapter`, `addition`, `filtration`, `nmr`, `chromatography`, `vessel`, `heating`, `holding` or `other` |
| `credits`                  | Optional `author` and `license`                                                                                                                          |
| `units`                    | `"mm"`                                                                                                                                                   |
| `grounded`                 | `true` for equipment that stays put when something attached to it moves: a stand, a hotplate                                                             |
| `shapes`                   | The drawing (below)                                                                                                                                      |
| `joints`, `holds`          | Where other pieces connect (below)                                                                                                                       |
| `params`, `parts`          | Values a user changes, and the shapes they move (below)                                                                                                  |
| `liquids`                  | Closed regions a liquid level fills                                                                                                                      |
| `labels`                   | Named points where a caption or a molecule can be pinned                                                                                                 |
| `clip`                     | `{"size": "15/25"}` for a joint clip. Its frame is the seat's: the socket mouth at the origin, +y into the socket.                                       |
| `tube`                     | `{"width_mm", "material", "color", "ends"}` for tubing drawn along a centre line stored on each placed copy                                              |

### Shapes

Each shape has an `id`, a `layer`, a `material`, a `role` and a `path` in SVG path syntax (`M L H V C S Q T A Z`).

- `layer`: `back`, `body`, `inner` or `front`. A setup paints every back layer, then the glass, then the inner layers, then the body details, then every front layer, so one clamp finger passes behind a neck and the other in front.
- `depth` (−8 to 8) orders shapes within a layer across a setup.
- `material`: `glass`, `frosted`, `ptfe`, `rubber`, `plastic`, `metal`, `porcelain`, `cork`, `paper`, `silica`, `sand`, `liquid` or `ink` (painted like outlines, for a stopcock bore). `color` overrides the paint. Filled `frosted` shapes without `color` (and not `style: "shaded"`) automatically receive 45° ground-glass hatching at full size and a flat pale-grey tint in browser cards.
- `role`: Body-layer `glass` shapes join one silhouette, like fused glass. `solid` paints a fill and an outline, and `fill` paints the interior by itself. Use `detail` for a 0.4 pt line. Preview format 0 also supports `outline` (a 0.6 pt line) and `fine` (a 0.25 pt line for micro tubing, bellows and packing). Liquid regions must sit inside the glass.
- `style`: `line` or `shaded` limits a shape to one style, such as a highlight.
- `detail`: optional `full` (canvas/export only) or `card` (simplified icon interior in browser cards only); omit to draw in both.
- `part`: the movable part the shape belongs to.
- `when`: `{"stopcock": ["open", "all"]}` draws the shape only in those states.

### Joints

- **Taper** (ground glass): `size` is one of `10/18`, `14/20`, `14/23`, `15/25`, `19/22`, `19/28`, `19/38`, `24/29`, `29/42`; `gender` is `M` or `F`. ReShiki draws the socket or cone itself, so every 15/25 joint looks and seats alike. For a socket (`F`), `at` is the centre of the mouth and `dir` points out of it; draw your neck so that it meets the socket's base, L + 4 mm inside the mouth, at the size's neck diameter (13 mm for 15/25). For a cone (`M`), `at` is the shoulder centre and `dir` points to the tip; your tube ends 3.6 mm behind the shoulder; optional `"drip_tip": true` adds a bevelled glass drip tip when unseated. A cone that is not ground glass, such as a rubber septum or a PTFE sleeve, sets `"draw": "none"` and draws its own end; its `at` must sit on that drawing.
- **Plug.** Set `family` to `hose`, `compression`, `npt`, `stopper`, `septum`, `thermometer`, `nmr` or `stir`. Place `at` at the end of the barb, stem or opening. For compression fittings, `size_mm` is the nominal tube outside diameter. Use `6.35` for ¼-inch tubing and `6` for 6 mm tubing. Compression ends mate when their nominal sizes match exactly. A female compression opening can set `insertion_mm` to the depth of its internal tube stop. Draw `at` at the visible mouth with `dir` pointing outward so tubes snap at the opening and seat at the stop.
- **NPT.** Use plug family `npt` with nominal `size_mm: 6.35` for the initial **1/4 in NPT** thread. This nominal pipe size is not the outside diameter; the rim and snap target use 13.716 mm. NPT joins only an opposite-gender NPT port of the exact same nominal size. It cannot join compression, hose, metric tubing, or a different thread standard. Its frame is the illustrated connection plane. NPT does not use the compression-only `insertion_mm` field.
- `part` moves the joint with a part. `poses` gives it another position in a state: `{"turn": {"r1": {"at": [..], "dir": [..]}}}`.

A seated cone sits 0.06 L outside the socket mouth (2.52 mm for 29/42).

### Holds

A segment something grips or slides along: `kind` is `rail` (a stand rod), `slider` (a boss head), `grip` (a neck) or `jaw` (a clamp), with `from`, `to` and `diameter_mm` (one number, or `[min, max]` for a jaw).

For a rigid tube passing through a fitting, use `tube_span` on each straight
section of the tube and `through_bore` along the fitting's complete passage.
Both use one numeric `diameter_mm`, the nominal tube outside diameter. They
mate only when those diameters match exactly and the whole bore fits inside
the tube span. A tube span accepts multiple fittings. Each bore accepts one
tube. The axes may run in either direction. Sliding stops before either end
of the fitting would pass a tube endpoint.

These mechanical holds attach the fitting along the tube, which remains one
graphic across all fittings.
A bent rigid tube can expose several straight spans on that same graphic.
Use ordinary shapes for rigid tubing and the `tube` field for flexible hoses.
To switch between exterior and section artwork without releasing a
seat, keep the holds fixed and unconditional, and apply `when` only to the
shapes. Draw the tube on `body` and the fitting on `front`, leaving the
section's passage unfilled where the continuous tube should show.

- `part` moves the hold with a part, as a clamp's jaw tilts with its head.
- `fit` names a millimetre `range` parameter that a jaw or slider sets to the diameter it closes on, so a clamp's fingers meet the neck.
- `when`: `{"jaw": ["closed"]}` holds only in those states; an open jaw lets go of the neck, and closing it on a neck takes hold again.

### Physical tube specifications

Optional `tube_spec` describes one physical tube independently of its display
size or Exterior/Section state. It does not turn a rigid tube into a flexible
hose. For example:

```json
"tube_spec": {
  "material": "stainless_steel",
  "od_mm": 6.35,
  "id_mm": 4.57,
  "ends": ["a", "b"],
  "length": { "fixed_mm": 0, "params": ["length"] }
}
```

Materials are `stainless_steel`, `borosilicate_glass`, `quartz`, `ptfe`,
`polyethylene` and `copper`. The inside diameter is optional and must be
smaller than the outside diameter. The two ends name distinct joints.
Cut length is `fixed_mm` plus the current values of the named millimetre
range parameters. A fixed tube can use an empty parameter list. For a 90°
bend of centreline radius 20 mm, use `fixed_mm: 31.41592653589793` and the
two straight-leg length parameters. Count the complete cut tube, including
the ends inserted into compression fittings, rather than the visible gap
between fittings. View switches, rotation and resizing the illustration
do not change this length.

Use axial `stretch` parts on straight tube shapes, end joints and their
`tube_span` holds to change length without changing the diameter. A rigid
elbow can translate with one leg while a second leg stretches along its own
axis. Keep span/end IDs stable and holds unconditional across views. The
standard adjustment solver carries attached endpoint pieces and retains
mechanical seats that still fit; a shortened span releases a bore that no
longer fits completely.

The model's `equipment::parts_list(doc, selection)` reports one row per
placed equipment ID, with the actual name, variant and optional physical
tube dimensions. An empty selection includes the whole document. From/To
list endpoint seats; a free end stays free. Through fittings are reported
separately from endpoints and do not split the tube or add tube items.
The report does not infer fluid paths through equipment internals. Existing
drawings keep their embedded revisions. The original three revision-1
compression-tube geometries have a fixed-dimension report fallback; other
pieces without this option remain ordinary equipment rows.

### Parameters and parts

- `range`: `min`, `max`, `default` and `unit` (`mm`, `deg` or `fraction`).
- `states`: a list of `states` and a `default` state.
- `fill`: the liquid level of a `liquid` region, from 0 to 1: the share of the region's drawn area below the surface. The surface stays level on the page when the piece turns.
- `color`: the colour of a `liquid` region.

A part names one parameter and a `motion`, measured from the parameter's default, so the shapes as drawn are the default pose:

- `translate`: millimetres per unit, `[x, y]`.
- `rotate`: `{"pivot", "degrees_per_unit"}`.
- `scale`: `{"pivot", "per_unit"}`, a uniform factor of 1 + per_unit × (value − default), for a balloon.
- `stretch`: `{"pivot", "axis", "per_unit"}`, the same along one axis only, for clamp fingers around a thicker neck.
- `per_state`: an SVG matrix `[a, b, c, d, e, f]` per state, for a valve that lifts.

A part may name a `parent` part, up to 4 deep, and a `handle` (`at`, `gesture` `drag` or `toggle`).

## Limits

256 shapes, 32 joints, 16 holds, 16 parameters, 32 parts and 8 liquid regions per piece; 20,000 path points; coordinates within ±2000 mm; text up to 200 printable characters; 64 keywords.

## For developers

The format, validator, evaluator and paint plan live in `crates/model/src/equipment/`. The fixtures in `crates/model/src/equipment/fixtures/` cover the hard cases: a three-way stopcock, a J. Young valve, a cow adapter turned to each receiver, a clamp that tilts and fits the neck, a thermometer's depth, an NMR sample height, a balloon, hoses, angled side necks and a Kugelrohr train. `paint-plans.json` pins the geometry each one produces at every state and at both ends of every range. After an intentional change, run `RESHIKI_UPDATE_PIECE_GOLDENS=1 cargo test --locked -p reshiki-model --lib equipment`, then `bun fmt crates/model/src/equipment/fixtures/paint-plans.json`, and review the diff.
