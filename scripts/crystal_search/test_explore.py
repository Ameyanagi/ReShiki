# SPDX-License-Identifier: MIT OR Apache-2.0
"""No network or model weights are needed for the explorer regression tests."""

import contextlib
import hashlib
import io
import json
import shutil
import subprocess
import sys
import tempfile
import unittest
from collections import Counter
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))

from crystal_search import explore


class TestExplorer(unittest.TestCase):
    def test_steep_ternary_faces_tile_elemental_triangle_once(self):
        # Rounding the 1/7 and 1/11 fractions independently used to produce
        # seven overlapping polygons covering 110% of the elemental triangle.
        counts = [(1, 0, 0), (0, 1, 0), (0, 0, 1), (3, 3, 1), (5, 5, 1), (4, 2, 1), (7, 3, 1)]
        elements = ["Na", "Cl", "O"]
        rows = []
        for i, group in enumerate(counts):
            energy = -13.875451 * min(group) / sum(group)
            rows.append(
                dict(
                    id=i,
                    species=[elements[j] for j, n in enumerate(group) for _ in range(n)],
                    cell_ang=[[15, 0, 0], [0, 15, 0], [0, 0, 15]],
                    positions_ang=[[x, 0, 0] for x in range(sum(group))],
                    energy_ev_per_atom=energy,
                    formation_ev_per_atom=energy,
                    above_hull_ev_per_atom=0,
                )
            )
        # A shallow depression outside the solver tolerance splits the flat face.
        for shift, expected_faces in [(0, 4), (-5e-11, 4), (-1e-8, 7)]:
            with self.subTest(shift=shift):
                rows[4]["formation_ev_per_atom"] = -13.875451 / 11 + shift
                data = explore.build_payload(
                    dict(elements=elements, candidates=rows), "result.json"
                )
                self.assertEqual(data["candidates"][3]["fracs"][2], 1 / 7)
                self.assertEqual(data["candidates"][4]["fracs"][2], 1 / 11)
                self.assertEqual(
                    data["candidates"][4]["formation_ev_per_atom"], rows[4]["formation_ev_per_atom"]
                )
                facets = data["ternary_facets"]
                self.assertEqual(len(facets), expected_faces)
                self.assertEqual(len({frozenset(face) for face in facets}), expected_faces)
                xy = {c["formula"]: c["fracs"][1:] for c in data["compositions"]}
                edges = Counter()
                area = 0
                for face in facets:
                    face_area = 0
                    for j, b in enumerate(face):
                        a = face[j - 1]
                        edges[a, b] += 1
                        face_area += xy[a][0] * xy[b][1] - xy[a][1] * xy[b][0]
                    self.assertGreater(face_area, 0)
                    area += face_area
                self.assertAlmostEqual(area, 1, places=12)
                for (a, b), count in edges.items():
                    self.assertEqual(count, 1)
                    self.assertEqual(edges[b, a], 0 if a in elements and b in elements else 1)

    def test_periodic_shell(self):
        result = explore.analyze_structure(
            ["Na", "Cl"],
            [[0, 2.82, 2.82], [2.82, 0, 2.82], [2.82, 2.82, 0]],
            [[0, 0, 0], [2.82, 0, 0]],
        )
        self.assertEqual(result["avg_cn"], 6)
        self.assertAlmostEqual(result["min_dist"], 2.82)
        self.assertEqual(sum(n[1] < 3 for n in result["neighbors"][0]), 6)

    def test_campaign_generator_membership_and_escaping(self):
        unsafe = '</script><b title="&">injected'
        members = [
            dict(source_index=1, candidate_id=7),
            dict(source_index=0, candidate_id=7),
            dict(source_index=0, candidate_id=unsafe),
        ]
        candidate = dict(
            id=10,
            species=["Al"],
            cell_ang=[[3, 0, 0], [0, 3, 0], [0, 0, 3]],
            positions_ang=[[0, 0, 0]],
            family_id=10,
            family_size=3,
            source_index=1,
            source_candidate_id=7,
            members=members,
            energy_ev_per_atom=-3.5,
        )
        options = [
            dict(explore=True, random_only=False, seed=2**64 - 1),
            dict(method=unsafe, explore=True),
            dict(random_only=True),
            dict(explore=False, random_only=False),
        ]
        sources = [
            dict(
                model=unsafe if i == 0 else "test",
                options=opts,
                source_index=i,
                path="private-path",
                family_count=int(i < 2),
                unique_families=0,
            )
            for i, opts in enumerate(options)
        ]
        campaign = dict(
            experiment="campaign_single_points",
            model="common",
            sources=sources,
            candidates=[candidate],
        )
        page = explore.render_html(explore.build_payload(campaign, "ranked.json"))
        self.assertNotIn("</script><b", page)
        self.assertNotIn("private-path", page)
        payload = json.loads(
            page.split('id="reshiki-data" type="application/json">')[1].split("</script>")[0]
        )
        self.assertEqual(payload["family_count"], 1)
        self.assertEqual(payload["run"]["model"], "common")
        self.assertEqual(payload["run"]["experiment"], "campaign_single_points")
        runs = payload["run"]["sources"]
        self.assertEqual([s["method"] for s in runs], ["explore", unsafe, "random", "evolution"])
        self.assertEqual(runs[0]["model"], unsafe)
        self.assertEqual(runs[0]["seed"], str(2**64 - 1))
        self.assertEqual([s["family_count"] for s in runs], [1, 1, 0, 0])
        row = payload["candidates"][0]
        self.assertEqual(row["members"], members)
        self.assertEqual(row["generator_runs"], "1, 2")
        self.assertEqual(row["source_index"], 1)
        self.assertEqual(row["source_candidate_id"], 7)
        self.assertEqual(row["family_size"], 3)
        with self.assertRaisesRegex(ValueError, "Inconsistent members"):
            explore.build_payload(
                dict(campaign, candidates=[dict(candidate, source_index=2)]), "ranked.json"
            )
        members[0]["source_index"] = -1
        with self.assertRaisesRegex(ValueError, "Unknown generator"):
            explore.build_payload(campaign, "ranked.json")

        native = explore.build_payload([candidate], "result.json")
        self.assertNotIn("sources", native["run"])
        self.assertNotIn("members", native["candidates"][0])

    def test_pooled_reference_comparison(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        d = Path(directory.name)
        result, check, out = d / "result.json", d / "check.json", d / "explorer.html"
        (d / "attempts.jsonl").write_text("unrelated log")
        c = dict(
            species=["Al"],
            cell_ang=[[3, 0, 0], [0, 3, 0], [0, 0, 3]],
            positions_ang=[[0, 0, 0]],
            family_id=1,
            space_group_symbol="Pm-3m",
            label="</script><b>fake",
        )
        result.write_text(
            json.dumps(
                dict(
                    sources=[],
                    families=[{}],
                    elements=["Al"],
                    candidates=[
                        dict(c, id=1, energy_ev_per_atom=-3.5, family_representative=True),
                        dict(c, id=2, energy_ev_per_atom=-3.4, family_representative=False),
                    ],
                )
            )
        )
        report = dict(
            experiment="search_stability",
            result_sha256=hashlib.sha256(result.read_bytes()).hexdigest(),
            database_version="test",
            reference_count=1,
            threshold_mev_per_atom=50,
            candidates=[
                dict(
                    candidate_id=i,
                    augmented_above_hull_mev_per_atom=(i - 1) * 100,
                    cross_check=dict(augmented_above_hull_mev_per_atom=(2 - i) * 10),
                    mp_matches=[dict(material_id="test-1")],
                    augmented_decomposition=[],
                )
                for i in (1, 2)
            ],
        )
        check.write_text(json.dumps(report))
        cmd = [str(result), "--stability", str(check), "--out", str(out), "--candidate", "2"]
        with contextlib.redirect_stderr(io.StringIO()):
            self.assertEqual(explore.main(cmd), 0)
            text = out.read_text()
            self.assertNotIn("</script><b>fake", text)
            payload = json.loads(
                text.split('id="reshiki-data" type="application/json">')[1].split("</script>")[0]
            )
            self.assertEqual(payload["selection"], 1)
            self.assertEqual(payload["family_count"], 1)
            self.assertNotIn("sources", payload["run"])
            self.assertEqual(payload["candidates"][1]["checked_gap"], 100)
            self.assertFalse(payload["comparison"]["cross_hull"])
            self.assertEqual(payload["candidates"][1]["cross_hull_gap"], 0)
            self.assertEqual(payload["candidates"][0]["match_ids"], "test-1")
            self.assertIsNone(payload["attempts_summary"])
            with self.assertRaises(SystemExit):
                explore.main(cmd)
            result.write_text(result.read_text() + "\n")
            with self.assertRaises(SystemExit):
                explore.main(cmd[:3])

    @unittest.skipUnless(shutil.which("node"), "Node is needed to exercise the embedded plot code")
    def test_hull_selector(self):
        # Two polymorphs exchange rank. A third formula is far above the secondary hull.
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        root = Path(directory.name)
        result, check = root / "result.json", root / "check.json"
        phases = [["Na"], ["Cl"], ["O"], ["Na", "Cl", "O"], ["Na", "Cl", "O"]]
        rows = [
            dict(
                id=i,
                species=phase,
                cell_ang=[[5, 0, 0], [0, 5, 0], [0, 0, 5]],
                positions_ang=[[x, x, x] for x in range(len(phase))],
                energy_ev_per_atom=-3 + i / 10,
                formation_ev_per_atom=0 if i < 3 else -0.5 + (i - 3) / 10,
                above_hull_ev_per_atom=0.1 if i == 4 else 0,
            )
            for i, phase in enumerate(phases)
        ]
        warning = "Oxygen reference #2 is unusual"
        result.write_text(
            json.dumps(dict(elements=["Na", "Cl", "O"], candidates=rows, warnings=[warning]))
        )
        check.write_text(
            json.dumps(
                dict(
                    experiment="search_stability",
                    result_sha256=hashlib.sha256(result.read_bytes()).hexdigest(),
                    database_version="test",
                    reference_count=2,
                    threshold_mev_per_atom=50,
                    reference_evaluator=dict(model="main"),
                    cross_check=dict(
                        evaluator=dict(model="cross</script><b>"), count=5, selection="all"
                    ),
                    candidates=[
                        dict(
                            candidate_id=i,
                            augmented_above_hull_mev_per_atom=gap,
                            hull_lowering_mev_per_atom=60 if i == 1 else 0,
                            augmented_decomposition=[],
                            mp_matches=[],
                            cross_check=dict(
                                energy_ev_per_atom=-i,
                                augmented_above_hull_mev_per_atom=other,
                                hull_lowering_mev_per_atom=75 if i == 0 else 0,
                                augmented_decomposition=[
                                    dict(source="candidate", id=2, formula="O", fraction=1)
                                ]
                                if i == 0
                                else [],
                            ),
                        )
                        for i, (gap, other) in enumerate(
                            [(0, 0), (0, 0), (0, 500), (30, 90), (130, 0)]
                        )
                    ],
                )
            )
        )
        output = io.StringIO()
        with contextlib.redirect_stdout(output):
            self.assertEqual(explore.main([str(result), "--stability", str(check)]), 0)
        # Use the generated script and its serialized payload with a minimal DOM.
        test = """
        const assert = require("node:assert/strict");
        const html = require("node:fs").readFileSync(0, "utf8");
        const textContent = html.split('id="reshiki-data" type="application/json">')[1].split("</script>")[0];
        const dom = {}, window = {};
        const document = {
          createElement: () => ({}),
          documentElement: {getAttribute(){}},
          getElementById: id => dom[id] ??= {
            textContent, addEventListener(){}, querySelectorAll(){return []},
            querySelector(){return this}, after(note){this.note=note}, focus(){}
          }
        };
        const script = html.split("<script>")[1].split("// --- Bootstrap ---")[0];
        eval(script + `
          const dot = () => compositions.find(c => c.count === 2);
          const plot = () => dom["plot-body"].innerHTML;
          renderHeader();
          renderPlot();
          renderViewerHeader();
          assert(dom.check.innerHTML.includes("cross&lt;/script&gt;&lt;b&gt; hull by 75.00 meV/atom"));
          assert(dom.check.innerHTML.includes("Oxygen reference #2 is unusual"));
          assert(dom.check.innerHTML.includes("single-point energies"));
          assert(!dom.check.innerHTML.includes("</script><b>"));
          state.selectedIdx = 1;
          renderViewerHeader();
          assert(dom.check.innerHTML.includes("main hull by 60.00 meV/atom"));
          assert(!dom.check.innerHTML.includes("Oxygen reference #2 is unusual"));
          assert(onHull({gap:1e-7}));
          assert(!onHull({gap:1e-6}));
          assert(!onHull({gap:null}));
          assert(!hullText({gap:1e-6}).includes("+0.00 "));
          assert.equal(activeHull.key, "primary");
          assert.equal(dot().gap, 30);
          assert.equal(dot().best_idx, 3);
          assert(!plot().includes("<polygon"));
          assert(plot().includes("+30.00 meV/atom"));
          assert(!dom["header-card"].innerHTML.includes("</script><b>"));
          const choose = key => {
            const picker=dom["hull-select"];
            picker.selectedIndex = hulls.findIndex(h => h.key === key);
            picker.onchange();
          };
          choose("secondary");
          assert.equal(dot().best_idx, 4);
          assert.equal(dot().gap, 0);
          assert(!plot().includes("<polygon"));
          assert(!plot().includes("1 unavailable"));
          state.stabilityFilter = "HULL";
          assert.deepEqual(getFilteredCandidates().map(c => c.idx).sort(), [0,1,4]);
          state.stabilityFilter = "50";
          assert(!getFilteredCandidates().some(c => c.idx === 2));
          state.stabilityFilter = "ALL";
          assert.equal(getFilteredCandidates().at(-1).idx, 2);
          choose("sampled");
          assert.equal(dot().best_idx, 3);
          assert.equal(CANDIDATES[4].gap, 100);
          assert(plot().includes("<polygon"));
          choose("primary");
          assert.equal(dot().gap, 30);
          assert(!plot().includes("<polygon"));
        })();`);
        """
        subprocess.run(["node", "-e", test], input=output.getvalue(), text=True, check=True)


if __name__ == "__main__":
    unittest.main()
