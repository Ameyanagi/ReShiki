use super::*;
use crate::{
    atom_labels::{Carbons, HydrogenIsotopeLabels, HydrogenPosition, Owner, stereo_text},
    document::Annotation,
    linked_properties::Property,
    typography::{Script, TextAlign, TextSpan},
};

fn face(s: &TextStyle) -> u8 {
    u8::from(s.bold) + 2 * u8::from(s.italic) + 4 * u8::from(s.underline)
}
fn carbon_attributes(mode: Carbons) -> [(&'static str, String); 2] {
    [
        (
            "ShowTerminalCarbonLabels",
            yes(matches!(mode, Carbons::Terminal | Carbons::All)).into(),
        ),
        (
            "ShowNonTerminalCarbonLabels",
            yes(matches!(mode, Carbons::Internal | Carbons::All)).into(),
        ),
    ]
}

impl Writer<'_> {
    pub(super) fn text(
        &mut self,
        parent: Key,
        text: &str,
        format: &TextFormat,
        attrs: impl IntoIterator<Item = (&'static str, String)>,
    ) -> Result<Key> {
        let node = self.tree.add(Some(parent), "t", attrs)?;
        let mut end = 0;
        for span in &format.spans {
            if !(end <= span.start && span.start < span.end && span.end <= text.len()) {
                return Err(invalid("Invalid text style range"));
            }
            if span.start > end {
                self.text_run(
                    node,
                    text.get(end..span.start)
                        .ok_or_else(|| invalid("Invalid UTF-8 style boundary"))?,
                    &format.style,
                )?;
            }
            self.text_run(
                node,
                text.get(span.start..span.end)
                    .ok_or_else(|| invalid("Invalid UTF-8 style boundary"))?,
                &span.style,
            )?;
            end = span.end;
        }
        if end < text.len() || text.is_empty() {
            self.text_run(
                node,
                text.get(end..)
                    .ok_or_else(|| invalid("Invalid UTF-8 style boundary"))?,
                &format.style,
            )?;
        }
        Ok(node)
    }
    fn text_run(&mut self, parent: Key, text: &str, s: &TextStyle) -> Result<()> {
        let font = self.font(&s.family)?;
        let color = self.color(s.color)?;
        let face = face(s)
            | match s.script {
                Script::Subscript => 32,
                Script::Superscript => 64,
                Script::Normal => {
                    if s.formula {
                        96
                    } else {
                        0
                    }
                }
            };
        let node = self.tree.add(
            Some(parent),
            "s",
            [
                ("font", font),
                ("size", number(real(s.size_pt))),
                ("face", face.to_string()),
                ("color", color),
            ],
        )?;
        self.tree.node_mut(node)?.text = Some(text.into());
        Ok(())
    }
    pub(super) fn atoms(
        &mut self,
        graph: &crate::chemistry::graph::Graph,
        stereocentres: &[bool],
        frame_bond: impl Fn(&crate::document::Bond) -> bool,
        contacts: &[Vec<usize>],
    ) -> Result<()> {
        let doc = self.doc;
        let enhanced_stereo = doc.atoms.iter().any(|a| a.stereo_group.is_some());
        let valences = graph.provisional_valences().map_err(invalid)?;
        let isotope_labels = HydrogenIsotopeLabels::new(doc);
        let mut degrees: HashMap<u64, usize> = HashMap::new();
        // Centers whose wedges/hashes all show frame projection.
        let mut frame_centers: HashMap<u64, bool> = HashMap::new();
        for b in &doc.bonds {
            for id in [b.a, b.b] {
                *degrees.entry(id).or_default() += 1;
            }
            if frame_bond(b) {
                *frame_centers.entry(b.a).or_insert(true) &= b.projection;
            }
        }
        // A grouped donation draws one line at the metal and none at its
        // donor carbons. Only label visibility uses this painted degree.
        for group in contacts {
            for (i, &index) in group.iter().enumerate() {
                let bond = doc.bonds.get(index).ok_or(Error::Limit)?;
                *degrees.get_mut(&bond.a).ok_or(Error::Limit)? -= 1;
                if i != 0 {
                    *degrees.get_mut(&bond.b).ok_or(Error::Limit)? -= 1;
                }
            }
        }
        for (i, a) in doc.atoms.iter().enumerate() {
            let label_h = u32::from(
                graph
                    .atoms
                    .get(i)
                    .ok_or_else(|| invalid("Missing chemical atom"))?
                    .explicit_hydrogens,
            ) + valences
                .get(i)
                .ok_or_else(|| invalid("Missing chemical valence"))?
                .implicit_hydrogens;
            let atomic_number = graph
                .atoms
                .get(i)
                .ok_or_else(|| invalid("Missing chemical atom"))?
                .atomic_number;
            let node = self.tree.add(
                Some(self.fragment),
                "n",
                [
                    ("id", (i + 3).to_string()),
                    ("p", self.position(a.position)),
                    ("Element", atomic_number.to_string()),
                ],
            )?;
            self.atom_nodes.push(node);
            self.objects.push((a.id, node));
            let centre = *stereocentres.get(i).ok_or(Error::Limit)?;
            if let Some(group) = a.stereo_group.filter(|_| centre) {
                let number = u16::try_from(group.number).map_err(|_| {
                    invalid("CDXML/CDX stereo group numbers must be between 1 and 65535")
                })?;
                self.tree.set(
                    node,
                    "EnhancedStereoType",
                    match group.kind {
                        crate::stereo_groups::Kind::And => "And",
                        crate::stereo_groups::Kind::Or => "Or",
                    },
                )?;
                self.tree
                    .set(node, "EnhancedStereoGroupNum", number.to_string())?;
            } else if enhanced_stereo && centre {
                self.tree.set(node, "EnhancedStereoType", "Absolute")?;
            }
            // Mark depth cues so ChemDraw won't infer tetrahedral stereo.
            if frame_centers.get(&a.id) == Some(&true) {
                self.tree.set(node, "AS", "N")?;
            }
            if let Some(color) = a.display.highlight {
                let color = self.color(color)?;
                self.tree.set(node, "highlightColor", color)?;
            }
            for (key, value) in [
                ("Charge", i64::from(a.charge)),
                ("Isotope", i64::from(a.isotope)),
            ] {
                if value != 0 {
                    self.tree.set(node, key, value.to_string())?;
                }
            }
            if a.radical_electrons != 0 {
                self.tree.set(
                    node,
                    "Radical",
                    // CDXML has no three- or four-electron radical. Like the
                    // MOL writer's RAD, an odd count reads as a doublet and an
                    // even one as a triplet; the hydrogen count written below
                    // keeps the formula.
                    match a.radical_electrons {
                        2 if a.singlet => "Singlet",
                        n if n % 2 == 1 => "Doublet",
                        _ => "Triplet",
                    },
                )?;
            }
            if let Some(kind) = a.attachment {
                self.tree.set(node, "NodeType", kind.cdxml())?;
                let members = a
                    .centroid
                    .iter()
                    .map(|id| self.atom_xml(*id))
                    .collect::<Result<Vec<_>>>()?
                    .join(" ");
                self.tree.set(node, "Attachments", members)?;
                // Semantic nodes have no element or text label in ChemDraw.
                self.tree
                    .node_mut(node)?
                    .attrs
                    .retain(|(key, _)| *key != "Element");
                continue;
            }
            if self.generic_atom(node, a)? {
                continue;
            }
            if self.variable_labels
                && let Some(label) = &a.display.variable
            {
                // A display label on an unspecified atom is not a query atom
                // or an abbreviation with an invented molecular definition.
                self.tree.set(node, "NodeType", "Unspecified")?;
                self.tree.set(node, "NumHydrogens", "0")?;
                let mut style = a
                    .text_style
                    .clone()
                    .unwrap_or_else(|| doc.drawing_style.text_style());
                let manual = !a.display.label_scripts.is_empty();
                let runs = crate::typography::effective_label_runs(&a.display);
                let condensed = crate::atom_labels::condensed_label(label).is_some();
                // ChemDraw's Formula face draws an uncharged condensed label
                // (CCl2, CO2Et) exactly like these runs, so it keeps that face.
                let formula = !manual
                    && condensed
                    && runs
                        .iter()
                        .all(|(_, script)| *script != Script::Superscript);
                let spans = if !formula
                    && (manual || runs.iter().any(|(_, script)| *script != Script::Normal))
                {
                    // Explicit scripts preserve the visible typography without
                    // asking ChemDraw to reinterpret counts or charge text.
                    style.script = Script::Normal;
                    style.formula = false;
                    runs.into_iter()
                        .map(|(range, script)| TextSpan {
                            start: range.start,
                            end: range.end,
                            style: TextStyle {
                                script,
                                ..style.clone()
                            },
                        })
                        .collect()
                } else {
                    // Labels without scripts and uncharged condensed labels keep
                    // the existing export path, formula face included.
                    style.formula |= condensed;
                    Vec::new()
                };
                // ChemDraw's flush justification matches the attachment side;
                // a chosen character has no ChemDraw equivalent and stays native.
                // ChemDraw 26 keeps the choice only with the node's
                // LabelDisplay; without it, paste re-lays the text out as
                // Automatic. It replaces the hydrogen side, which free text
                // lacks but a ChemDraw import may have filled from this value.
                let attachment = a.display.label_attachment.cdxml();
                self.tree
                    .set(node, "LabelDisplay", attachment.unwrap_or("Auto"))?;
                let justification =
                    attachment.map(|value| ("LabelJustification", value.to_owned()));
                let text = self.text(
                    node,
                    label,
                    &TextFormat {
                        style,
                        spans,
                        ..Default::default()
                    },
                    std::iter::once(("p", self.position(a.position))).chain(justification),
                )?;
                if manual {
                    // Standard object names survive CDX without adding a
                    // rendered annotation or changing chemical interpretation.
                    // This distinguishes deliberate scripts that happen to
                    // match the automatic formula look from automatic export.
                    self.tree
                        .set(text, "Name", "ReShiki manual label scripts")?;
                }
                continue;
            }
            if crate::attachments::hidden(a, doc) {
                // Keep the chemical wildcard and its bonds for editable copy,
                // but omit its editing handle from destination applications.
                self.tree.set(node, "Visible", "no")?;
                self.tree.set(node, "NodeType", "Unspecified")?;
                self.tree.set(node, "NumHydrogens", "0")?;
                // ChemDraw converts a textless Element=0 to carbon on save.
                // The hidden sentinel preserves its unspecified identity.
                self.text(
                    node,
                    "*",
                    &TextFormat::default(),
                    [("p", self.position(a.position))],
                )?;
                continue;
            }
            if super::ligands::implicit_carbon(a, doc) {
                self.tree.set(node, "IgnoreWarnings", "yes")?;
            }
            // A typed charge or other explicit label without hydrogens (N+,
            // O-) writes zero, or import would add automatic hydrogens. Plain
            // carbons keep their skeletal vertex in external readers.
            let no_hydrogens =
                a.no_implicit && a.explicit_h == 0 && (a.charge != 0 || a.element != "C");
            if (a.explicit_h != 0 || no_hydrogens) && !super::ligands::implicit_carbon(a, doc) {
                self.tree
                    .set(node, "NumHydrogens", a.explicit_h.to_string())?;
            }
            if !a.marks.is_empty() || a.radical_electrons > 2 {
                self.tree.set(node, "NumHydrogens", label_h.to_string())?;
            }
            let mut s = a
                .text_style
                .clone()
                .unwrap_or_else(|| doc.drawing_style.text_style());
            s.script = Script::Normal;
            s.formula = false;
            let isotope_symbol = isotope_labels.symbol(a);
            let isotope = if a.isotope != 0 && isotope_symbol.is_none() {
                a.isotope.to_string()
            } else {
                String::new()
            };
            let mut label = format!("{isotope}{}", isotope_symbol.unwrap_or(a.element.as_str()));
            let mut spans = Vec::new();
            if !isotope.is_empty() {
                spans.push(TextSpan {
                    start: 0,
                    end: isotope.len(),
                    style: TextStyle {
                        script: Script::Superscript,
                        ..s.clone()
                    },
                });
            }
            let show = a.display.hydrogens.unwrap_or(doc.atom_labels.hydrogens);
            if label_h != 0 && show && a.element != "H" {
                let hydrogen_style = TextStyle {
                    color: a.display.hydrogen_color.unwrap_or(s.color),
                    ..s.clone()
                };
                let start = label.len();
                label.push('H');
                if hydrogen_style.color != s.color {
                    spans.push(TextSpan {
                        start,
                        end: label.len(),
                        style: hydrogen_style.clone(),
                    });
                }
                if label_h > 1 {
                    let start = label.len();
                    label.push_str(&label_h.to_string());
                    spans.push(TextSpan {
                        start,
                        end: label.len(),
                        style: TextStyle {
                            script: Script::Subscript,
                            ..hydrogen_style
                        },
                    });
                }
            }
            if a.charge != 0 && !a.display.hide_charge && !a.marks.iter().any(|m| m.kind.charge()) {
                let start = label.len();
                if a.charge.unsigned_abs() > 1 {
                    label.push_str(&a.charge.unsigned_abs().to_string());
                }
                label.push(if a.charge > 0 { '+' } else { '-' });
                spans.push(TextSpan {
                    start,
                    end: label.len(),
                    style: TextStyle {
                        script: Script::Superscript,
                        ..s.clone()
                    },
                });
            }
            let degree = degrees.get(&a.id).copied().unwrap_or(0);
            let mode = a.display.carbons.unwrap_or(doc.atom_labels.carbons);
            let visible = a.element != "C"
                || a.isotope != 0
                || a.radical_electrons != 0
                || degree == 0
                || mode == Carbons::All
                || mode == Carbons::Terminal && degree == 1
                || mode == Carbons::Internal && degree > 1;
            if !visible {
                let font = self.font(&s.family)?;
                let color = self.color(s.color)?;
                for (key, value) in [
                    ("LabelFont", font),
                    ("LabelSize", number(real(s.size_pt))),
                    ("LabelFace", face(&s).to_string()),
                    ("LabelColor", color),
                ] {
                    self.tree.set(node, key, value)?;
                }
            } else {
                self.text(
                    node,
                    &label,
                    &TextFormat {
                        style: s,
                        spans,
                        ..Default::default()
                    },
                    [
                        ("p", self.position(a.position)),
                        ("LabelAlignment", "Auto".into()),
                    ],
                )?;
            }
        }
        Ok(())
    }
    pub(super) fn bonds(&mut self) -> Result<()> {
        let doc = self.doc;
        // A generated ligand's folded coordinates need not specify E/Z.
        // Keep independent molecules in the drawing on the ordinary path.
        let mut donors = doc
            .bonds
            .iter()
            .filter(|b| b.is_dative())
            .map(|b| b.a)
            .peekable();
        let coordinated: HashSet<_> = if donors.peek().is_some() {
            crate::molecule_names::components(doc, donors)
                .into_iter()
                .flatten()
                .collect()
        } else {
            HashSet::new()
        };
        for b in &doc.bonds {
            let id = self.id()?;
            let order = match b.order {
                0 => "hydrogen".into(),
                4 | 7 => "1.5".into(),
                5 => "dative".into(),
                6 => "4".into(),
                _ => b.order.to_string(),
            };
            let display = |s: &str| -> Result<&'static str> {
                Ok(match s {
                    "plain" => "Solid",
                    "dashed" => "Dash",
                    "dotted" => "Dot",
                    "bold" => "Bold",
                    "hashed" => "Hash",
                    "wedge" => "WedgeBegin",
                    "wedge_end" => "WedgeEnd",
                    "hash" => "WedgedHashBegin",
                    "hash_end" => "WedgedHashEnd",
                    "hollow_wedge" => "HollowWedgeBegin",
                    "hollow_wedge_end" => "HollowWedgeEnd",
                    "wavy" => "Wavy",
                    _ => return Err(invalid("Unsupported bond display")),
                })
            };
            let solid_dative = b.is_dative() && b.display == "solid";
            let primary = if solid_dative {
                "Solid"
            } else {
                display(&b.display)?
            };
            let color = self.color(b.color)?;
            let n = self.tree.add(
                Some(self.fragment),
                "b",
                [
                    ("id", id),
                    ("B", self.atom_xml(b.a)?),
                    ("E", self.atom_xml(b.b)?),
                    ("Order", order),
                    ("Display", primary.into()),
                    ("color", color),
                ],
            )?;
            let marker = if solid_dative {
                Some(crate::exchange::SOLID_DATIVE_TAG)
            } else if b.order == 2
                && b.stereo_authoritative
                && b.stereo.is_none()
                && b.display == "plain"
                && b.secondary_display.is_none()
                && coordinated.contains(&b.a)
            {
                Some(crate::exchange::UNSPECIFIED_STEREO_TAG)
            } else {
                None
            };
            if let Some(name) = marker {
                self.tree
                    .add(Some(n), "objecttag", [("Name", name.into())])?;
            }
            if b.order == 4 && b.projection {
                self.tree.set(n, "IgnoreWarnings", "yes")?;
            }
            if let Some(color) = b.highlight {
                let color = self.color(color)?;
                self.tree.set(n, "highlightColor", color)?;
            }
            if let Some(second) = &b.secondary_display {
                self.tree.set(n, "Display2", display(second)?)?;
            }
            use crate::bonds::DoublePosition;
            if b.double_position != DoublePosition::Auto && matches!(b.order, 2 | 7) {
                self.tree.set(
                    n,
                    "DoublePosition",
                    match b.double_position {
                        DoublePosition::Auto => "Auto",
                        DoublePosition::Left => "Left",
                        DoublePosition::Right => "Right",
                        DoublePosition::Center => "Center",
                    },
                )?;
            }
            if b.order == 0 {
                self.tree.set(n, "Order", "1")?;
                self.tree.set(n, "Display", "Dash")?;
                self.tree.set(n, "Display2", "DottedHydrogen")?;
            }
            if b.order == 7 && b.display == "dashed" {
                self.tree.set(n, "Display2", "Dash")?;
            }
            self.bond_nodes.push(n);
        }
        Ok(())
    }
    pub(super) fn circles(&mut self, rings: &[Vec<usize>]) -> Result<()> {
        let doc = self.doc;
        let edges: HashMap<_, _> = doc
            .bonds
            .iter()
            .map(|b| ((b.a.min(b.b), b.a.max(b.b)), b))
            .collect();
        let projected = crate::aromatic::circles(doc);
        for ring in rings {
            self.spend(ring.len())?;
            let atoms = ring
                .iter()
                .map(|i| {
                    doc.atoms
                        .get(*i)
                        .ok_or_else(|| invalid("Invalid aromatic ring"))
                })
                .collect::<Result<Vec<_>>>()?;
            let [first, _, _, ..] = atoms.as_slice() else {
                return Err(invalid("Invalid aromatic ring"));
            };
            let bonds = atoms
                .iter()
                .zip(atoms.iter().cycle().skip(1))
                .map(|(a, b)| {
                    edges
                        .get(&(a.id.min(b.id), a.id.max(b.id)))
                        .copied()
                        .ok_or_else(|| invalid("Missing aromatic edge"))
                })
                .collect::<Result<Vec<_>>>()?;
            if bonds.iter().any(|b| b.order != 4) {
                continue;
            }
            if let Some(circle) = projected.iter().find(|c| {
                c.projected_axes.is_some()
                    && c.atoms.len() == atoms.len()
                    && atoms.iter().all(|a| c.atoms.contains(&a.id))
            }) {
                self.projected_circle(circle, first.id)?;
                continue;
            }
            let points: Vec<P> = atoms.iter().map(|a| a.position.into()).collect();
            let center = P {
                x: points.iter().map(|p| p.x).sum::<f64>() / points.len() as f64,
                y: points.iter().map(|p| p.y).sum::<f64>() / points.len() as f64,
            };
            let mut distances = Vec::new();
            let mut lengths = Vec::new();
            for (a, b) in points.iter().zip(points.iter().cycle().skip(1)) {
                let (dx, dy) = (b.x - a.x, b.y - a.y);
                let length = dx.hypot(dy);
                if length < 0.1 {
                    break;
                }
                let t = (((center.x - a.x) * dx + (center.y - a.y) * dy) / length.powi(2))
                    .clamp(0., 1.);
                distances.push((center.x - a.x - t * dx).hypot(center.y - a.y - t * dy));
                lengths.push(length);
            }
            if distances.len() != points.len() {
                continue;
            }
            let style = &doc.drawing_style;
            let style_real = if style.is_default() || style.is_legacy_default() {
                default_real
            } else {
                real
            };
            let radius = distances
                .into_iter()
                .reduce(f64::min)
                .ok_or_else(|| invalid("Empty ring"))?
                - lengths.iter().sum::<f64>() / lengths.len() as f64
                    * style_real(doc.drawing_style.bond_spacing_ratio);
            if radius <= style_real(doc.drawing_style.line_width_pt) * 42. / 14.4 * 2. {
                continue;
            }
            let color = self.color(bonds.first().ok_or_else(|| invalid("Empty ring"))?.color)?;
            let id = self.id()?;
            let major = center.add(radius, 0.);
            let minor = center.add(0., radius);
            let artwork = self.tree.add(
                Some(self.fragment),
                "graphic",
                [
                    ("id", id),
                    ("GraphicType", "Oval".into()),
                    ("OvalType", "Circle".into()),
                    (
                        "BoundingBox",
                        format!("{} {}", self.position(major), self.position(center)),
                    ),
                    ("Center3D", format!("{} 0", self.position(center))),
                    ("MajorAxisEnd3D", format!("{} 0", self.position(major))),
                    ("MinorAxisEnd3D", format!("{} 0", self.position(minor))),
                    ("color", color),
                ],
            )?;
            self.atom_artwork.insert(artwork, first.id);
        }
        Ok(())
    }
    pub(super) fn labels(&mut self) -> Result<()> {
        let doc = self.doc;
        let settings = &doc.atom_labels;
        let atom_stereo = crate::atom_labels::atom_stereo_texts(doc);
        let enhanced_stereo = doc.atoms.iter().any(|a| a.stereo_group.is_some());
        for (k, v) in carbon_attributes(settings.carbons) {
            self.tree.set(0, k, v)?;
        }
        for (k, v) in [
            ("HideImplicitHydrogens", !settings.hydrogens),
            ("ShowAtomStereo", settings.stereo),
            ("ShowBondStereo", settings.stereo),
        ] {
            self.tree.set(0, k, yes(v))?;
        }
        if enhanced_stereo {
            self.tree
                .set(0, "ShowAtomEnhancedStereo", yes(settings.stereo_groups))?;
        }
        for a in &doc.atoms {
            let n = self.atom_node(a.id)?;
            let d = &a.display;
            if let Some(mode) = d.carbons {
                for (k, v) in carbon_attributes(mode) {
                    self.tree.set(n, k, v)?;
                }
            }
            if let Some(show) = d.hydrogens {
                self.tree.set(n, "HideImplicitHydrogens", yes(!show))?;
            }
            // A free text label's flush choice was already written.
            if self.tree.get(n, "LabelDisplay")?.is_none() {
                self.tree.set(
                    n,
                    "LabelDisplay",
                    match d.hydrogen_position {
                        HydrogenPosition::Auto => "Auto",
                        HydrogenPosition::Left => "Left",
                        HydrogenPosition::Right => "Right",
                        HydrogenPosition::Above => "Above",
                        HydrogenPosition::Below => "Below",
                    },
                )?;
            }
            if let Some(number) = &d.number {
                self.tree.set(n, "AtomNumber", &number.text)?;
                self.tree.set(n, "ShowAtomNumber", "yes")?;
                self.indicator(
                    n,
                    Owner::Number(a.id),
                    &number.text,
                    &number.style,
                    number.offset,
                    a.position.into(),
                )?;
            }
            let show = d.stereo.show.unwrap_or(settings.stereo);
            self.tree.set(n, "ShowAtomStereo", yes(show))?;
            if enhanced_stereo {
                let show = d.stereo_group.show.unwrap_or(settings.stereo_groups);
                self.tree.set(n, "ShowAtomEnhancedStereo", yes(show))?;
            }
            if show && let Some(text) = atom_stereo.get(&a.id) {
                self.indicator(
                    n,
                    Owner::AtomStereo(a.id),
                    text,
                    &d.stereo.style,
                    d.stereo.offset,
                    a.position.into(),
                )?;
            }
        }
        for (i, b) in doc.bonds.iter().enumerate() {
            let n = *self
                .bond_nodes
                .get(i)
                .ok_or_else(|| invalid("Missing bond node"))?;
            let d = &b.indicator;
            let show = d.show.unwrap_or(settings.stereo);
            self.tree.set(n, "ShowBondStereo", yes(show))?;
            if show && let Some(cip) = &b.cip_label {
                let a = P::from(self.atom(b.a)?.position);
                let c = P::from(self.atom(b.b)?.position);
                self.indicator(
                    n,
                    Owner::BondStereo(b.a, b.b),
                    &stereo_text(cip, settings),
                    &d.style,
                    d.offset,
                    P {
                        x: (a.x + c.x) / 2.,
                        y: (a.y + c.y) / 2.,
                    },
                )?;
            }
        }
        Ok(())
    }
    fn indicator(
        &mut self,
        node: Key,
        owner: Owner,
        text: &str,
        style: &TextStyle,
        offset: Option<Point>,
        anchor: P,
    ) -> Result<()> {
        let metrics = self
            .options
            .atom_indicators
            .unwrap_or_default()
            .iter()
            .find(|i| i.owner == owner && i.text == text);
        let (width, height, origin, style) = if let Some(m) = metrics {
            (
                real(m.width),
                real(m.height),
                P::from(m.origin),
                m.style.clone(),
            )
        } else {
            let width = text.chars().count() as f64 * real(style.size_pt) * 0.6 / self.scale;
            let height = real(style.size_pt) / self.scale;
            let offset = offset.map(P::from).unwrap_or(P {
                x: 0.,
                y: -height * 1.3,
            });
            (
                width,
                height,
                anchor.add(offset.x - width / 2., offset.y - height / 2.),
                style.clone(),
            )
        };
        let tag = self.tree.add(
            Some(node),
            "objecttag",
            [
                (
                    "Name",
                    if matches!(owner, Owner::Number(_)) {
                        "number"
                    } else {
                        "stereo"
                    }
                    .into(),
                ),
                ("TagType", "Unknown".into()),
            ],
        )?;
        let format = if matches!(owner, Owner::Number(_)) {
            TextFormat {
                style,
                ..Default::default()
            }
        } else {
            crate::atom_labels::indicator_format(
                text,
                &style,
                self.doc.atom_labels.roman_stereo_parentheses,
            )
        };
        self.text(
            tag,
            text,
            &format,
            [
                ("p", self.position(origin.add(0., height * 0.9))),
                (
                    "BoundingBox",
                    format!(
                        "{} {}",
                        self.position(origin),
                        self.position(origin.add(width, height))
                    ),
                ),
                ("CaptionLineHeight", "variable".into()),
            ],
        )?;
        Ok(())
    }
    /// ChemDraw's linked property text: a `chemicalproperty` that names the
    /// caption and the molecule's fragment (when it holds only this molecule),
    /// atoms and bonds, so ChemDraw keeps the lines up to date. A caption with
    /// a property ChemDraw has no checked type for stays plain text. The name
    /// line was written as text of its own ([`Self::annotations`]).
    pub(super) fn property_captions(&mut self) -> Result<()> {
        let doc = self.doc;
        for link in &doc.property_captions {
            let Some(types) = chemdraw_types(link) else {
                continue;
            };
            let caption = self
                .objects
                .iter()
                .find(|(id, _)| Some(*id) == link.annotation)
                .map(|(_, key)| *key)
                .ok_or_else(|| invalid("Missing property caption"))?;
            let atoms = link
                .atoms
                .iter()
                .map(|id| self.atom_node(*id))
                .collect::<Result<Vec<_>>>()?;
            let ids = atoms
                .iter()
                .map(|key| self.tree.value(*key, "id"))
                .collect::<Result<std::collections::HashSet<_>>>()?;
            let mut basis = Vec::new();
            let fragment = atoms
                .first()
                .and_then(|key| self.tree.node(*key).ok()?.parent)
                .ok_or_else(|| invalid("Missing property fragment"))?;
            let only_this = self.tree.node(fragment)?.children.iter().all(|key| {
                self.tree.node(*key).is_ok_and(|n| n.tag != "n")
                    || self
                        .tree
                        .get(*key, "id")
                        .is_ok_and(|id| id.is_some_and(|id| ids.contains(id)))
            });
            if only_this {
                basis.push(self.tree.value(fragment, "id")?);
            }
            for key in &atoms {
                basis.push(self.tree.value(*key, "id")?);
            }
            for key in &self.bond_nodes {
                if self.tree.get(*key, "B")?.is_some_and(|id| ids.contains(id)) {
                    basis.push(self.tree.value(*key, "id")?);
                }
            }
            let id = self.id()?;
            let display = self.tree.value(caption, "id")?;
            self.tree.add(
                Some(self.page),
                "chemicalproperty",
                [
                    ("id", id),
                    ("ChemicalPropertyDisplayID", display),
                    ("ChemicalPropertyIsActive", "yes".into()),
                    ("ChemicalPropertyType", types),
                    ("BasisObjects", basis.join(" ")),
                ],
            )?;
        }
        Ok(())
    }
    /// Each annotation as ChemDraw text. A linked caption's name line becomes
    /// text of its own above the property lines: ChemDraw keeps no linked
    /// chemical name, and in ChemDraw 26 a name type in linked text stops it
    /// updating the other lines.
    /// Return the wrapped sizes for backgrounds in table cells.
    pub(super) fn annotations(&mut self) -> Result<HashMap<u64, (f32, f32)>> {
        let doc = self.doc;
        let cells = crate::scene::table::Layout::selected_annotations(doc, |_| true);
        let mut cell_sizes = HashMap::new();
        let scale = self.scale;
        for a in &doc.annotations {
            // Request metrics describe the stored caption. The scene constrains
            // cell text along its baseline and can split even an unbroken word.
            let effective = cells
                .as_ref()
                .map_or(std::borrow::Cow::Borrowed(a), |cells| cells.annotation(a));
            let in_cell = matches!(effective, std::borrow::Cow::Owned(_));
            let a = effective.as_ref();
            let cell_layout = in_cell.then(|| crate::typography::cell_layout(&a.text, &a.format));
            let cell_metrics = cell_layout.as_ref().map(|layout| {
                if a.background.is_some() {
                    cell_sizes.insert(a.id, (layout.width, layout.height));
                }
                let baseline = layout.fragments.first().map_or_else(
                    || crate::style::text_ascent(&a.format.style),
                    |run| run.position.y + crate::style::text_ascent(&run.style),
                );
                TextMetrics {
                    width: (f64::from(layout.width) * scale) as f32,
                    height: (f64::from(layout.height) * scale) as f32,
                    baseline: (f64::from(baseline) * scale) as f32,
                }
            });
            let measured = cell_metrics
                .as_ref()
                .or_else(|| self.options.text_layout.and_then(|t| t.get(&a.id)));
            let named = doc.property_captions.iter().any(|link| {
                link.annotation == Some(a.id)
                    && link.properties.first() == Some(&Property::Name)
                    && chemdraw_types(link).is_some()
            });
            let Some(end) = a.text.find('\n').filter(|_| named) else {
                let node = self.annotation(a, measured)?;
                self.objects.push((a.id, node));
                continue;
            };
            // Laid out like the canvas: each part's own width, and the
            // property lines below the name however many rows it wraps to.
            let width = measured.map_or_else(|| f64::from(a.size().0), |m| real(m.width) / scale);
            // Both parts keep the caption's alignment edge or center.
            let factor = match a.format.alignment {
                TextAlign::Center => 0.5,
                TextAlign::Right => 1.,
                _ => 0.,
            };
            let edge = f64::from(a.position.x) + width * factor;
            let pivot = cell_layout.as_ref().map_or_else(
                || a.centre(),
                |layout| a.position.offset(layout.width / 2., layout.height / 2.),
            );
            let part = |range: std::ops::Range<usize>, y: f32| {
                let text = &a.text[range.clone()];
                let mut format = a.format.clone();
                // Its own first letter's style sets the part's line height.
                format.style = a.format.at(range.start).clone();
                // Outside a cell only the name wraps. Inside, both parts
                // share the width derived for the whole caption.
                if range.start > 0 && !in_cell {
                    format.width_pt = None;
                    format.name_breaks = false;
                }
                format.spans = a
                    .format
                    .spans
                    .iter()
                    .filter(|s| s.start < range.end && range.start < s.end)
                    .map(|s| TextSpan {
                        start: s.start.max(range.start) - range.start,
                        end: s.end.min(range.end) - range.start,
                        style: s.style.clone(),
                    })
                    .collect();
                let mut part = Annotation {
                    text: text.into(),
                    format,
                    ..a.clone()
                };
                let (w, h) = if in_cell {
                    let layout = crate::typography::cell_layout(&part.text, &part.format);
                    (layout.width, layout.height)
                } else {
                    part.size()
                };
                part.position = Point::new((edge - f64::from(w) * factor) as f32, y);
                // Each part keeps its place in the turned caption.
                let centre = part.position.offset(w / 2., h / 2.);
                let moved = centre.turned(pivot, a.angle);
                part.position = part.position.offset(moved.x - centre.x, moved.y - centre.y);
                let metrics = TextMetrics {
                    width: (f64::from(w) * scale) as f32,
                    height: (f64::from(h) * scale) as f32,
                    baseline: part.format.style.size_pt * 0.9,
                };
                (part, metrics, h)
            };
            let (name, name_metrics, name_height) = part(0..end, a.position.y);
            let (properties, metrics, _) = part(end + 1..a.text.len(), a.position.y + name_height);
            let name = self.annotation(&name, Some(&name_metrics))?;
            let properties = self.annotation(&properties, Some(&metrics))?;
            // The property text first: the ChemDraw link looks it up. Both
            // join the caption's drawing group.
            self.objects.push((a.id, properties));
            self.objects.push((a.id, name));
        }
        Ok(cell_sizes)
    }

    pub(super) fn annotation(
        &mut self,
        a: &Annotation,
        measured: Option<&TextMetrics>,
    ) -> Result<Key> {
        let f = &a.format;
        let s = &f.style;
        let (width, height, baseline) = match measured {
            Some(m) => (real(m.width), real(m.height), real(m.baseline)),
            // Turned text turns about its laid-out centre, so it needs its
            // laid-out box.
            None if a.angle != 0. => {
                let (w, h) = a.size();
                (
                    real(w) * self.scale,
                    real(h) * self.scale,
                    real(s.size_pt) * 0.9,
                )
            }
            None => (
                f.width_pt.map(real).unwrap_or_else(|| {
                    a.text
                        .split('\n')
                        .map(|s| s.chars().count())
                        .max()
                        .unwrap_or(0) as f64
                        * real(s.size_pt)
                        * 0.6
                }),
                a.text.split('\n').count() as f64 * real(s.size_pt) * real(f.line_spacing),
                real(s.size_pt) * 0.9,
            ),
        };
        if [width, height, baseline]
            .iter()
            .any(|v| !v.is_finite() || *v < 0.)
        {
            return Err(invalid("Invalid text metrics"));
        }
        let origin = P::from(a.position);
        let factor = match f.alignment {
            TextAlign::Center => 0.5,
            TextAlign::Right => 1.,
            _ => 0.,
        };
        let (w, h) = (width / self.scale, height / self.scale);
        // ChemDraw turns text about its anchor; ReShiki about its centre.
        let (centre, angle) = (origin.add(w / 2., h / 2.), real(a.angle));
        let anchor = origin
            .add(w * factor, baseline / self.scale)
            .turned(centre, angle);
        let corners = [(0., 0.), (w, 0.), (w, h), (0., h)]
            .map(|(x, y)| origin.add(x, y).turned(centre, angle));
        let (origin, far) = corners
            .iter()
            .fold((corners[0], corners[0]), |(lo, hi), p| {
                (
                    P {
                        x: lo.x.min(p.x),
                        y: lo.y.min(p.y),
                    },
                    P {
                        x: hi.x.max(p.x),
                        y: hi.y.max(p.y),
                    },
                )
            });
        let id = self.id()?;
        let node = self.text(
            self.page,
            &a.text,
            f,
            [
                ("id", id),
                // A caption is text even when it looks like a molecular
                // formula. ChemDraw otherwise converts it into an atom
                // label with its own inferred chemical graph on paste.
                ("InterpretChemically", "no".into()),
                ("p", self.position(anchor)),
                (
                    "BoundingBox",
                    format!("{} {}", self.position(origin), self.position(far)),
                ),
                (
                    "CaptionJustification",
                    match f.alignment {
                        TextAlign::Center => "Center",
                        TextAlign::Right => "Right",
                        TextAlign::Justified => "Full",
                        _ => "Left",
                    }
                    .into(),
                ),
                (
                    "CaptionLineHeight",
                    number(
                        (real(s.size_pt) * real(f.line_spacing) * 1000.).round_ties_even() / 1000.,
                    ),
                ),
            ],
        )?;
        if let Some(width) = f.width_pt {
            // Cell margins can leave less space than a stored paragraph
            // permits. Limit only the editable whole-point wrap hint.
            let width = real(width).round_ties_even().clamp(10., 2000.);
            self.tree
                .set(node, "WordWrapWidth", format!("{width:.0}"))?;
        }
        if angle != 0. {
            // Degrees in 16.16 fixed point.
            self.tree.set(
                node,
                "RotationAngle",
                format!("{:.0}", (angle * 65536.).round_ties_even()),
            )?;
        }
        Ok(node)
    }
}

/// ChemDraw's types for the caption's property lines, when every one has a
/// checked type. The name line has none.
fn chemdraw_types(link: &crate::linked_properties::PropertyCaption) -> Option<String> {
    let types = link
        .properties
        .iter()
        .filter(|p| **p != Property::Name)
        .map(|p| p.chemdraw().map(|code| code.to_string()))
        .collect::<Option<Vec<_>>>()?;
    (!types.is_empty()).then(|| types.join(" "))
}

#[cfg(test)]
mod tests;
