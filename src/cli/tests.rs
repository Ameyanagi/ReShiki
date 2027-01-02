use super::{
    args::{
        Calc, CalcTask, Calculate, Compose, Convert, CubeRequest, Export, Input, Labels, Name,
        Output, PredictNmr, Preview, ReadOutput, Render, Schema, Source, SvgText, Ts, parse,
    },
    *,
};
use reshiki_agent::ops::{
    budget::Budgets,
    documents::{EXPORT_FORMATS, IMPORT_FORMATS},
};
use reshiki_xtb_worker::protocol::{
    Conventions, Method, ScfRetry, ScfSettings, SolvationState, Solvent, SolventCorrection,
    SolventModel,
};
use serde_json::Value;
use std::path::PathBuf;

async fn call(tokens: &[&str]) -> (i32, String, String) {
    let args = tokens.iter().map(OsString::from).collect();
    call_os(args).await
}

async fn call_os(args: Vec<OsString>) -> (i32, String, String) {
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = run_with(args, &mut out, &mut err).await;
    (
        code,
        String::from_utf8(out).unwrap(),
        String::from_utf8(err).unwrap(),
    )
}

fn parsed(tokens: &[&str]) -> Result<Command, String> {
    let (name, rest) = tokens.split_first().unwrap();
    let rest: Vec<OsString> = rest.iter().map(OsString::from).collect();
    parse(name.as_ref(), &rest)
}

fn export(to: &str, output: Output) -> Export {
    Export {
        format: to.into(),
        svg_text: SvgText::Outline,
        output,
        pages: false,
        force: false,
        receipt: false,
    }
}

fn convert(source: Source, from: &str, to: &str, output: Output) -> Command {
    Command::Convert(Convert {
        editable: true,
        input: Input {
            source,
            format: from.into(),
        },
        export: export(to, output),
        labels: None,
    })
}

#[tokio::test(flavor = "multi_thread")]
async fn help_prints_the_experimental_usage_to_stdout() {
    for name in ["help", "--help", "-h"] {
        let (code, out, err) = call(&[name]).await;
        assert_eq!(code, SUCCESS, "{name}");
        assert!(out.starts_with("Experimental:"), "{name}: {out}");
        assert_eq!(
            out.lines().nth(1),
            Some(format!("Usage: {PROGRAM} --cli <command> [options]").as_str())
        );
        assert!(err.is_empty(), "{name}: {err}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn help_describes_one_command() {
    for spec in commands::COMMANDS {
        let topic = spec.name;
        let usage = match topic {
            "help" => "<command> [options]",
            "schema" => "schema NAME",
            "skill" => "skill -o FOLDER",
            _ => topic,
        };
        let (code, out, err) = call(&["help", topic]).await;
        assert_eq!(code, SUCCESS, "{topic}");
        assert!(out.starts_with("Experimental:"), "{topic}: {out}");
        let prefix = format!("Usage: {PROGRAM} --cli {usage}");
        let line = out.lines().nth(1).unwrap();
        assert!(
            line == prefix || line.starts_with(&format!("{prefix} ")),
            "{out}"
        );
        assert!(err.is_empty(), "{topic}: {err}");
    }
    let (_, out, _) = call(&["help", "convert"]).await;
    assert!(out.contains(&EXPORT_FORMATS.join(", ")), "{out}");
    assert!(out.contains(&IMPORT_FORMATS.join(", ")), "{out}");
    let (_, out, _) = call(&["help", "compose"]).await;
    assert!(out.contains(&EXPORT_FORMATS.join(", ")), "{out}");
    let (_, out, _) = call(&["help", "render"]).await;
    assert!(out.contains("The image format: png, svg."), "{out}");
}

#[tokio::test(flavor = "multi_thread")]
async fn help_shows_the_examples() {
    let (_, out, _) = call(&["help"]).await;
    for example in [
        "convert --smiles 'CCO' -o ethanol.mol",
        "convert scheme.rsk -o figure.pdf",
        "render scheme.rsk -o preview.png",
        "analyze --smiles 'c1ccccc1O'",
        "name --smiles 'CC(=O)O'",
        "compose proposal.json -o scheme.svg",
    ] {
        assert!(
            out.contains(&format!("\n  {PROGRAM} --cli {example}\n")),
            "{example}: {out}"
        );
        // Every example parses.
        let tokens: Vec<&str> = example
            .split(' ')
            .map(|token| token.trim_matches('\''))
            .collect();
        assert!(parsed(&tokens).is_ok(), "{example}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn help_takes_at_most_one_known_command() {
    let (code, out, err) = call(&["help", "convert", "analyze"]).await;
    assert_eq!(code, USAGE);
    assert!(out.is_empty());
    assert_eq!(err, "reshiki: help takes at most one command\n");
    let (code, out, err) = call(&["help", "x"]).await;
    assert_eq!(code, USAGE);
    assert!(out.is_empty());
    assert_eq!(
        err,
        format!("reshiki: unknown command `x`; run `{PROGRAM} --cli help`\n")
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn info_prints_one_json_object_line() {
    let (code, out, err) = call(&["info"]).await;
    assert_eq!(code, SUCCESS);
    assert!(err.is_empty(), "{err}");
    let line = out.strip_suffix('\n').unwrap();
    assert!(!line.contains('\n'), "{out}");
    let info: serde_json::Value = serde_json::from_str(line).unwrap();
    assert_eq!(info["versions"]["document"], crate::document::VERSION);
    assert_eq!(info["versions"]["app"], crate::updates::CURRENT_VERSION);
    // The info tool's envelope, with the command line's formats beside it.
    assert_eq!(info["validation"], json!({"status": "valid"}));
    assert_eq!(info["warnings"], json!([]));
    assert_eq!(
        info["value"]["operation_api"],
        crate::envelope::OPERATION_API_VERSION
    );
    assert_eq!(info["value"]["formats"]["import"], json!(IMPORT_FORMATS));
    assert_eq!(info["cli"]["input_formats"], json!(IMPORT_FORMATS));
    assert_eq!(info["cli"]["output_formats"], json!(output_formats()));
    assert_eq!(info["api"]["stability"], "experimental");
    assert_eq!(
        info["api"]["operation_api"],
        crate::envelope::OPERATION_API_VERSION
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn info_takes_no_arguments() {
    let (code, out, err) = call(&["info", "x"]).await;
    assert_eq!(code, USAGE);
    assert!(out.is_empty());
    assert_eq!(err, "reshiki: info takes no arguments\n");
}

#[test]
fn discovery_command_lines_parse() {
    assert_eq!(parsed(&["tools"]), Ok(Command::Tools));
    for tokens in [&["schema", "proposal"][..], &["schema", "--", "proposal"]] {
        assert_eq!(parsed(tokens), Ok(Command::Schema(Schema::Proposal)));
    }
    assert_eq!(
        parsed(&["schema", "mechanism"]),
        Ok(Command::Schema(Schema::Mechanism))
    );
    for alias in ["help", "--help", "-h"] {
        for (tokens, topic, json) in [
            (vec![alias], None, false),
            (vec![alias, "convert"], commands::find("convert"), false),
            (vec![alias, "name"], commands::find("name"), false),
            (vec![alias, "--json"], None, true),
            (
                vec![alias, "--json", "convert"],
                commands::find("convert"),
                true,
            ),
            (
                vec![alias, "convert", "--json"],
                commands::find("convert"),
                true,
            ),
            (vec![alias, "--json", "name"], commands::find("name"), true),
            (vec![alias, "name", "--json"], commands::find("name"), true),
        ] {
            assert_eq!(
                parsed(&tokens),
                Ok(Command::Help { topic, json }),
                "{tokens:?}"
            );
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn mechanism_schema_extends_only_the_sketch_of_a_proposal() {
    let (code, out, err) = call(&["schema", "mechanism"]).await;
    assert_eq!(code, SUCCESS, "{err}");
    let mut extended: Value = serde_json::from_str(&out).unwrap();
    let proposal = reshiki_agent::schema();
    let sketch = &mut extended["properties"]["sketch"]["anyOf"][1];
    assert!(sketch["properties"]["brackets"].is_object());
    *sketch = proposal["properties"]["sketch"]["anyOf"][1].clone();
    assert_eq!(extended, proposal);
}

#[tokio::test(flavor = "multi_thread")]
async fn discovery_outputs_match_the_contract_goldens() {
    let tools_golden = include_str!("../../tests/fixtures/agent-contract/cli-tools.json");
    let help_golden = JSON_HELP_GOLDEN;
    #[cfg(feature = "desktop-lite")]
    let help_golden: &str = &{
        let mut help: Value = serde_json::from_str(help_golden).unwrap();
        let commands = help["commands"].as_array_mut().unwrap();
        commands.retain(|command| command["name"] != "skill");
        let orbital = commands
            .iter_mut()
            .find(|command| command["name"] == "render-orbital")
            .unwrap();
        orbital["usage"] = json!(
            "reshiki --cli render-orbital FILE -o OUT.svg|OUT.png [--force] \
             [--orbital NAME] [--spin alpha|beta] [--iso X] [--result N] \
             [--rotation W,X,Y,Z] [--theme light|dark] [--background #rrggbb] [--size PX]"
        );
        orbital["operand"]["help"] = json!("Read a ReShiki .rsk with saved orbital coefficients.");
        orbital["options"].as_array_mut().unwrap().retain(|option| {
            !["--method", "--charge", "--uhf", "--alpb"].contains(&option["flag"].as_str().unwrap())
        });
        format!("{help}\n")
    };
    let schema_golden = include_str!("../../tests/fixtures/agent-contract/proposal-schema.json");
    for (tokens, golden) in [
        (&["tools"][..], tools_golden),
        (&["help", "--json"][..], help_golden),
        (&["schema", "proposal"][..], schema_golden),
    ] {
        let (code, out, err) = call(tokens).await;
        assert_eq!(code, SUCCESS, "{tokens:?}: {err}");
        assert!(err.is_empty(), "{tokens:?}: {err}");
        assert_help_golden(&out, golden, &tokens.join(" "));
        let line = out.strip_suffix('\n').unwrap();
        let value: Value = serde_json::from_str(line).unwrap();
        assert_eq!(line, value.to_string(), "one minified JSON line");
    }
    let (_, out, _) = call(&["tools"]).await;
    let tools: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(tools["tools"], reshiki_agent::ops::catalog::catalog_json());
}

#[tokio::test(flavor = "multi_thread")]
async fn json_help_lists_every_command_and_option_in_order() {
    let (_, out, _) = call(&["help", "--json"]).await;
    let help: Value = serde_json::from_str(&out).unwrap();
    let commands = help["commands"].as_array().unwrap();
    let names: Vec<_> = commands
        .iter()
        .map(|command| command["name"].as_str().unwrap())
        .collect();
    let expected: Vec<_> = commands::COMMANDS.iter().map(|spec| spec.name).collect();
    assert_eq!(names, expected);
    let unique: std::collections::BTreeSet<_> = names.iter().collect();
    assert_eq!(
        unique.len(),
        names.len(),
        "each command appears exactly once"
    );
    for (command, spec) in commands.iter().zip(commands::COMMANDS) {
        let prefix = format!("{PROGRAM} --cli {}", spec.name);
        assert!(command["usage"].as_str().unwrap().starts_with(&prefix));
        let options = command["options"].as_array().unwrap();
        assert_eq!(options.len(), spec.options.len(), "{}", spec.name);
        for (option, spec) in options.iter().zip(spec.options) {
            assert_eq!(option["flag"], spec.flag);
            assert_eq!(option["value"], json!(spec.value));
            assert_eq!(
                option["default"],
                json!(spec.default.map(|default| default()))
            );
            assert_eq!(option["help"], spec.help);
            assert_eq!(option["sets"], json!(spec.sets));
            assert_eq!(option["equivalent"], json!(spec.equivalent));
        }
    }
}

#[cfg(not(feature = "xtb"))]
#[tokio::test]
async fn featureless_discovery_and_agent_references_hide_xtb_commands() {
    let (_, overview, _) = call(&["help"]).await;
    let (_, catalog, _) = call(&["help", "--json"]).await;
    let catalog: Value = serde_json::from_str(&catalog).unwrap();
    let reference = agent_reference();
    for name in [
        "calc",
        "calculate",
        "conformers",
        "ts",
        "scheme",
        "path-orbitals",
        "download-model",
        "simulate",
        "crystal-search",
    ] {
        if cfg!(feature = "mlip")
            && matches!(
                name,
                "ts" | "download-model" | "simulate" | "crystal-search"
            )
        {
            continue;
        }
        assert!(
            !overview
                .lines()
                .any(|line| line.trim_start().starts_with(&format!("{name} ")))
        );
        assert!(
            catalog["commands"]
                .as_array()
                .unwrap()
                .iter()
                .all(|command| command["name"] != name)
        );
        assert!(!reference.contains(&format!("### {PROGRAM} --cli {name}\n")));
        for query in [vec!["help", name], vec!["help", "--json", name]] {
            let (code, out, _) = call(&query).await;
            assert_eq!(code, USAGE);
            assert!(out.is_empty());
        }
    }
}

#[test]
fn download_model_accepts_only_the_explicit_pet_request_in_mlip_builds() {
    let command = parsed(&["download-model", "pet-oam-l"]);
    #[cfg(any(feature = "xtb", feature = "mlip"))]
    assert_eq!(command.unwrap(), Command::DownloadModel);
    #[cfg(not(any(feature = "xtb", feature = "mlip")))]
    assert!(command.is_err());
    for args in [
        &["download-model"][..],
        &["download-model", "mace-mp-0b3"],
        &["download-model", "https://example.org/model.ckpt"],
        &["download-model", "pet-oam-l", "file.ckpt"],
        &["download-model", "pet-oam-l", "--force"],
    ] {
        assert!(parsed(args).is_err(), "{args:?}");
    }
}

#[test]
#[cfg(any(feature = "xtb", feature = "mlip"))]
fn only_pet_calculations_get_the_adaptive_cli_budget() {
    for (args, expected) in [
        (
            &[
                "simulate",
                "si.extxyz",
                "--model",
                "pet-oam-l",
                "--task",
                "gradient",
            ][..],
            true,
        ),
        (
            &[
                "crystal-search",
                "--formula",
                "Au",
                "--also-model",
                "pet-oam-l",
                "--out",
                "a",
            ],
            true,
        ),
        (
            &[
                "crystal-search",
                "--formula",
                "Au",
                "--model",
                "pet-oam-l",
                "--out",
                "b",
            ],
            true,
        ),
        (
            &["crystal-search", "--formula", "Au", "--out", "pet-oam-l"],
            false,
        ),
        (&["download-model", "pet-oam-l"], false),
        (&["help", "simulate"], false),
    ] {
        assert_eq!(super::Parsed(parsed(args).unwrap()).uses_pet(), expected);
    }
}

#[test]
fn crystal_search_parses_fixed_and_binary_budgets() {
    use reshiki_xtb_worker::protocol::MlipDevice;

    let fixed = parsed(&["crystal-search", "--formula", "NaCl", "--out", "salt"]).unwrap();
    assert_eq!(
        fixed,
        Command::CrystalSearch(args::CrystalSearch {
            formula: Some("NaCl".into()),
            elements: None,
            formula_units: vec![1],
            max_atoms: 4,
            model: "orb-v3-conservative-20-omat",
            also_model: None,
            device: MlipDevice::Auto,
            workers: None,
            population: 12,
            max_relaxations_per_size: 48,
            steps: 300,
            seed: 42,
            random_only: false,
            explore: false,
            space_groups: false,
            live: false,
            budget: None,
            grow_to: None,
            restack: false,
            output: "salt".into(),
        })
    );
    let Command::CrystalSearch(si) = parsed(&[
        "crystal-search",
        "--formula",
        "Si",
        "--formula-units",
        "2,4,8",
        "--device",
        "gpu",
        "--workers",
        "2",
        "--model",
        "mace-mp-0b3",
        "--also-model",
        "orb-v3-conservative-20-omat",
        "--explore",
        "--space-groups",
        "--live",
        "--grow-to",
        "128",
        "--restack",
        "--budget",
        "36",
        "--out",
        "si",
    ])
    .unwrap() else {
        panic!()
    };
    assert_eq!(si.formula_units, [2, 4, 8]);
    assert_eq!(si.workers, Some(2));
    assert!(si.explore && si.live);
    assert_eq!(si.budget, Some(36));
    assert_eq!(si.grow_to, Some(128));
    assert!(si.restack);
    assert!(si.space_groups);
    assert_eq!(si.model, "mace-mp-0b3");
    assert_eq!(si.also_model, Some("orb-v3-conservative-20-omat"));

    let Command::CrystalSearch(binary) = parsed(&[
        "crystal-search",
        "--elements",
        "Na,Cl",
        "--max-atoms",
        "12",
        "--model",
        "orb-v3-conservative-20-omat",
        "--device",
        "cpu",
        "--workers",
        "8",
        "--population",
        "256",
        "--max-relaxations-per-size",
        "1",
        "--steps",
        "2000",
        "--random-only",
        "--seed",
        "0",
        "--out",
        "na-cl",
    ])
    .unwrap() else {
        panic!()
    };
    assert_eq!(binary.formula, None);
    assert_eq!(binary.elements.as_deref(), Some("Na,Cl"));
    assert_eq!(binary.max_atoms, 12);
    assert_eq!(binary.device, MlipDevice::Cpu);
    assert_eq!(binary.workers, Some(8));
    assert_eq!(binary.population, 256);
    assert_eq!(binary.max_relaxations_per_size, 1);
    assert_eq!(binary.steps, 2000);
    assert_eq!(binary.seed, 0);
    assert!(binary.random_only);
    assert_eq!(binary.output, PathBuf::from("na-cl"));
}

#[test]
fn crystal_search_parses_space_groups_and_secondary_models() {
    let base = &["crystal-search", "--formula", "Si", "--out", "run"][..];
    let Command::CrystalSearch(search) = parsed(
        &[
            base,
            &[
                "--space-groups",
                "--device",
                "cpu",
                "--also-model",
                "mace-mp-0b3",
            ],
        ]
        .concat(),
    )
    .unwrap() else {
        panic!()
    };
    assert!(search.explore && search.space_groups);
    assert_eq!(search.model, "orb-v3-conservative-20-omat");
    assert_eq!(search.also_model, Some("mace-mp-0b3"));
    for flags in [
        &["--space-groups", "--random-only"][..],
        &["--model", "mace-mp-0b3", "--also-model", "mace-mp-0b3"],
    ] {
        assert!(parsed(&[base, flags].concat()).is_err(), "{flags:?}");
    }
}

#[test]
fn crystal_search_accepts_pet_as_primary_or_secondary() {
    let base = &["crystal-search", "--formula", "Si", "--out", "run"][..];
    for (primary, secondary) in [
        ("pet-oam-l", "orb-v3-conservative-20-omat"),
        ("orb-v3-conservative-20-omat", "pet-oam-l"),
        ("mace-mp-0b3", "pet-oam-l"),
    ] {
        let args = [base, &["--model", primary, "--also-model", secondary]].concat();
        let Command::CrystalSearch(search) = parsed(&args).unwrap() else {
            panic!()
        };
        assert_eq!(search.model, primary);
        assert_eq!(search.also_model, Some(secondary));
    }
    let repeated = [base, &["--model", "pet-oam-l", "--also-model", "pet-oam-l"]].concat();
    assert!(parsed(&repeated).unwrap_err().contains("--also-model"));
}

#[test]
fn crystal_search_restack_requires_growth_which_enables_exploration() {
    let base = &["crystal-search", "--formula", "AuPdO2", "--out", "run"][..];
    for flags in [
        &["--restack"][..],
        &["--explore", "--restack"],
        &["--grow-to", "16", "--restack", "--random-only"],
    ] {
        assert!(parsed(&[base, flags].concat()).is_err(), "{flags:?}");
    }
    let Command::CrystalSearch(growth) = parsed(&[base, &["--grow-to", "16"]].concat()).unwrap()
    else {
        panic!()
    };
    assert!(growth.explore && !growth.restack);
    let Command::CrystalSearch(search) =
        parsed(&[base, &["--grow-to", "16", "--restack"]].concat()).unwrap()
    else {
        panic!()
    };
    assert!(search.restack && search.explore);
    assert_eq!(search.grow_to, Some(16));
}

#[test]
fn crystal_search_rejects_ambiguous_modes_and_invalid_budgets() {
    for args in [
        &["--out", "run"][..],
        &["--formula", "Si"],
        &["--formula", "Si", "--out", "-"],
        &["--formula", "Si", "--elements", "Na,Cl", "--out", "run"],
        &["--formula", "Si", "--max-atoms", "4", "--out", "run"],
        &[
            "--elements",
            "Na,Cl",
            "--formula-units",
            "1",
            "--out",
            "run",
        ],
        &["--elements", "Na,Cl", "--max-atoms", "13", "--out", "run"],
        &["--elements", "Na,Cl", "--max-atoms", "1", "--out", "run"],
        &["--formula", "Si", "--out", "run", "extra"],
        &[
            "--formula",
            "Si",
            "--out",
            "run",
            "--random-only",
            "--explore",
        ],
        &[
            "--formula",
            "Si",
            "--out",
            "run",
            "--model",
            "mace-mp-0b3",
            "--device",
            "cpu",
        ],
    ] {
        assert!(
            parsed(&[&["crystal-search"], args].concat()).is_err(),
            "{args:?}"
        );
    }
    for (flag, bad) in [
        ("--formula-units", "-2"),
        ("--formula-units", "1,"),
        ("--steps", "0"),
        ("--steps", "2001"),
        ("--population", "1"),
        ("--population", "257"),
        ("--workers", "0"),
        ("--workers", "9"),
        ("--workers", "1.5"),
        ("--max-relaxations-per-size", "0"),
        ("--budget", "0"),
        ("--grow-to", "257"),
        ("--max-relaxations-per-size", "10001"),
        ("--seed", "-1"),
        ("--model", "orbmol-v2"),
        ("--also-model", "orbmol-v2"),
        ("--also-model", "orb-v3-conservative-20-omat"),
        ("--device", "unknown"),
    ] {
        let message = parsed(&[
            "crystal-search",
            "--formula",
            "Si",
            "--out",
            "run",
            flag,
            bad,
        ])
        .unwrap_err();
        assert!(message.contains(flag), "{flag} {bad}: {message}");
    }
}

#[cfg(not(any(feature = "xtb", feature = "mlip")))]
#[tokio::test]
async fn crystal_search_without_mlip_reports_unavailability() {
    let (code, out, err) = call(&["crystal-search", "--formula", "Si", "--out", "si"]).await;
    assert_eq!(code, FAILURE);
    assert!(out.is_empty());
    assert!(err.contains("MLIP support"), "{err}");
}

#[cfg(any(feature = "xtb", feature = "mlip"))]
#[tokio::test]
async fn crystal_search_rejects_invalid_compositions_before_creating_output() {
    let dir = tempfile::tempdir().unwrap();
    let output = dir.path().join("run");
    for input in [
        &["--formula", "Xx"][..],
        &["--formula", "Si", "--budget", "49"],
        &[
            "--formula",
            "Si",
            "--formula-units",
            "1,2",
            "--budget",
            "23",
        ],
        &["--formula", "Si", "--formula-units", "0"],
        &["--formula", "NaCl", "--formula-units", "129"],
        &["--formula", "Al2O3", "--grow-to", "4"],
        &["--formula", "Si", "--formula-units", "2,2"],
        &["--elements", "Na,Na"],
        &["--elements", "Na,Cl,K,Br"],
        &["--elements", "Na,Cl,K", "--max-atoms", "2"],
        &["--elements", "Na,Cl,Na"],
    ] {
        let mut tokens = vec![
            OsString::from("crystal-search"),
            "--out".into(),
            output.clone().into_os_string(),
        ];
        tokens.extend(input.iter().map(OsString::from));
        let (code, out, err) = call_os(tokens).await;
        assert_eq!(code, USAGE, "{input:?}: {err}");
        assert!(out.is_empty());
        assert!(!output.exists());
    }
}

#[cfg(not(feature = "xtb"))]
#[tokio::test]
async fn conformers_without_xtb_reports_unavailability() {
    let (code, out, err) = call(&["conformers", "--smiles", "CCCCC", "-o", "out.xyz"]).await;
    assert_eq!(code, FAILURE);
    assert!(out.is_empty());
    assert_eq!(err, "reshiki: xTB is not included in this build\n");
}

#[cfg(all(unix, not(feature = "desktop-lite")))]
const SKILL_EXECUTABLE: &str = "/opt/reshiki/reshiki";
#[cfg(all(windows, not(feature = "desktop-lite")))]
const SKILL_EXECUTABLE: &str = r"C:\ReShiki\reshiki.exe";

#[cfg(not(feature = "desktop-lite"))]
#[test]
fn skill_command_lines_parse_without_resolving_the_executable() {
    use super::args::Skill;
    assert_eq!(
        parsed(&["skill", "-o", "FOLDER"]),
        Ok(Command::Skill(Skill {
            folder: "FOLDER".into(),
            name: "reshiki".into(),
            executable: None,
            force: false,
            receipt: false,
        }))
    );
    assert_eq!(
        parsed(&[
            "skill",
            "--name",
            "chem-2",
            "--executable",
            SKILL_EXECUTABLE,
            "--force",
            "-o",
            "FOLDER",
            "--receipt",
            "--"
        ]),
        Ok(Command::Skill(Skill {
            folder: "FOLDER".into(),
            name: "chem-2".into(),
            executable: Some(SKILL_EXECUTABLE.into()),
            force: true,
            receipt: true,
        }))
    );
    for name in ["a", "1", &"a".repeat(64)] {
        assert!(parsed(&["skill", "-o", "FOLDER", "--name", name]).is_ok());
    }
}

#[cfg(not(feature = "desktop-lite"))]
#[tokio::test(flavor = "multi_thread")]
async fn skill_usage_errors_exit_2_before_writing() {
    for (tokens, message) in [
        (vec!["skill"], "skill writes a folder; pass -o FOLDER"),
        (
            vec!["skill", "-o", "-"],
            "skill writes a folder; pass -o FOLDER",
        ),
        (
            vec!["skill", "-o", ""],
            "skill writes a folder; pass -o FOLDER",
        ),
        (vec!["skill", "-o"], "-o needs a value"),
        (
            vec!["skill", "-o", "FOLDER", "x"],
            "skill takes no input; unexpected `x`",
        ),
        (
            vec!["skill", "-o", "FOLDER", "--", "-x"],
            "skill takes no input; unexpected `-x`",
        ),
        (
            vec!["skill", "-o", "FOLDER", "--executable", "relative"],
            "--executable must be an absolute path",
        ),
        (
            vec!["skill", "-o", "FOLDER", "--executable", "/line\nbreak"],
            "--executable must not contain control characters",
        ),
        (
            vec!["skill", "-o", "FOLDER", "--from", "mol"],
            "skill does not take --from",
        ),
        // Flags only skill takes stay unknown options to the file commands.
        (
            vec!["convert", "a.mol", "--to", "svg", "--name", "reshiki"],
            "unknown option `--name`",
        ),
        (
            vec!["analyze", "a.mol", "--executable", SKILL_EXECUTABLE],
            "unknown option `--executable`",
        ),
        (
            vec!["skill", "-o", "FOLDER", "-o", "FOLDER"],
            "-o given more than once",
        ),
        (
            vec!["skill", "-o", "FOLDER", "--name", "a", "--name", "b"],
            "--name given more than once",
        ),
        (
            vec![
                "skill",
                "-o",
                "FOLDER",
                "--executable",
                SKILL_EXECUTABLE,
                "--executable",
                SKILL_EXECUTABLE,
            ],
            "--executable given more than once",
        ),
        (
            vec!["skill", "-o", "FOLDER", "--force", "--force"],
            "--force given more than once",
        ),
        (
            vec!["skill", "-o", "FOLDER", "--receipt", "--receipt"],
            "--receipt given more than once",
        ),
    ] {
        let (code, out, err) = call(&tokens).await;
        assert_eq!(code, USAGE, "{tokens:?}: {err}");
        assert!(out.is_empty());
        assert_eq!(err, format!("reshiki: {message}\n"));
    }
    for name in [
        "",
        "Reshiki",
        "--",
        "-reshiki",
        "reshiki-",
        "re--shiki",
        "claude",
        "my-claude-tools",
        "anthropic",
        "é",
        "a/b",
        &"a".repeat(65),
    ] {
        let (code, out, err) = call(&["skill", "-o", "FOLDER", "--name", name]).await;
        assert_eq!(code, USAGE, "{name}: {err}");
        assert!(out.is_empty());
        assert!(
            err.starts_with("reshiki: --name must be 1-64 lowercase letters"),
            "{err}"
        );
    }
}

#[cfg(all(unix, not(feature = "desktop-lite")))]
#[tokio::test(flavor = "multi_thread")]
async fn skill_name_and_executable_require_utf8() {
    use std::os::unix::ffi::OsStrExt;
    for (flag, message) in [
        ("--name", "--name must be UTF-8"),
        ("--executable", "--executable must be UTF-8"),
    ] {
        let args = vec![
            "skill".into(),
            "-o".into(),
            "FOLDER".into(),
            flag.into(),
            std::ffi::OsStr::from_bytes(b"/invalid/\xff").to_owned(),
        ];
        let (code, out, err) = call_os(args).await;
        assert_eq!(code, USAGE);
        assert!(out.is_empty());
        assert_eq!(err, format!("reshiki: {message}\n"));
    }
}

/// ReShiki Lite has no MCP server, so it neither lists nor writes the skill
/// and names full ReShiki where help mentions the server.
#[cfg(feature = "desktop-lite")]
#[tokio::test(flavor = "multi_thread")]
async fn desktop_lite_refuses_the_agent_skill_without_writing() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().to_str().unwrap();
    for tokens in [
        &["skill", "-o", path][..],
        &["skill", "-o", path, "--force", "--receipt"],
        &["skill"],
        &["help", "skill"],
        &["help", "--json", "skill"],
    ] {
        let (code, out, err) = call(tokens).await;
        assert_eq!(code, USAGE, "{tokens:?}");
        assert!(out.is_empty(), "{tokens:?}: {out}");
        assert!(
            err.contains("skill needs full ReShiki"),
            "{tokens:?}: {err}"
        );
    }
    assert_eq!(folder.path().read_dir().unwrap().count(), 0);
    for tokens in [&["help"][..], &["help", "info"], &["help", "tools"]] {
        let (_, out, _) = call(tokens).await;
        assert!(!out.contains("Agent Skill"), "{out}");
        assert!(!out.contains("reshiki --mcp"), "{out}");
    }
}

#[cfg(feature = "desktop-lite")]
#[tokio::test(flavor = "multi_thread")]
async fn desktop_lite_render_orbital_help_offers_only_saved_coefficients() {
    let (_, out, _) = call(&["help", "render-orbital"]).await;
    assert!(out.contains("from the coefficients saved"), "{out}");
    assert!(out.contains("Appearance → Pin to model"), "{out}");
    assert!(!out.contains("Keep full results"), "{out}");
    for absent in ["--method", "--charge", "--uhf", "--alpb", "xTB"] {
        assert!(!out.contains(absent), "{absent}: {out}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn json_help_for_one_command_preserves_the_other_fields() {
    let (_, out, _) = call(&["help", "--json"]).await;
    let full: Value = serde_json::from_str(&out).unwrap();
    for name in ["convert", "name"] {
        let command = full["commands"]
            .as_array()
            .unwrap()
            .iter()
            .find(|command| command["name"] == name)
            .unwrap()
            .clone();
        let mut expected = full.clone();
        expected["commands"] = json!([command]);
        for tokens in [["help", "--json", name], ["help", name, "--json"]] {
            let (code, out, err) = call(&tokens).await;
            assert_eq!(code, SUCCESS, "{tokens:?}");
            assert!(err.is_empty(), "{tokens:?}: {err}");
            assert_eq!(serde_json::from_str::<Value>(&out).unwrap(), expected);
        }
    }
}

#[test]
fn catalog_mappings_name_real_tool_arguments() {
    let catalog = reshiki_agent::ops::catalog::catalog_json();
    let tools = catalog.as_array().unwrap();
    for spec in commands::COMMANDS {
        for name in spec.tools {
            assert!(tools.iter().any(|tool| tool["name"] == *name), "{name}");
        }
        let sets = spec
            .operand
            .and_then(|operand| operand.sets)
            .into_iter()
            .chain(spec.options.iter().filter_map(|option| option.sets));
        let equivalents = spec.options.iter().filter_map(|option| option.equivalent);
        for (mapping, called) in sets
            .map(|mapping| (mapping, true))
            .chain(equivalents.map(|mapping| (mapping, false)))
        {
            let (tool, argument) = mapping.split_once('.').unwrap();
            assert_eq!(
                spec.tools.contains(&tool),
                called,
                "{}: {mapping}",
                spec.name
            );
            let tool = tools.iter().find(|entry| entry["name"] == tool).unwrap();
            assert!(
                tool["inputSchema"]["properties"].get(argument).is_some(),
                "{mapping}"
            );
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn no_command_prints_usage_to_stderr() {
    let (code, out, err) = call(&[]).await;
    assert_eq!(code, USAGE);
    assert!(out.is_empty());
    assert!(err.starts_with("Experimental:"), "{err}");
}

#[tokio::test(flavor = "multi_thread")]
async fn unknown_commands_point_to_help() {
    for token in ["bogus", "reshiki --cli"] {
        let (code, out, err) = call(&[token]).await;
        assert_eq!(code, USAGE);
        assert!(out.is_empty());
        assert_eq!(
            err,
            format!("reshiki: unknown command `{token}`; run `{PROGRAM} --cli help`\n")
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn version_prints_the_app_version_and_exits() {
    let (code, out, err) = call(&["--version"]).await;
    assert_eq!(code, SUCCESS);
    let mut lines = out.lines();
    let command = if cfg!(feature = "desktop-lite") {
        "reshiki-lite"
    } else {
        "reshiki"
    };
    assert_eq!(
        lines.next(),
        Some(format!("{command} {}", crate::updates::CURRENT_VERSION).as_str())
    );
    #[cfg(feature = "xtb")]
    {
        use reshiki_xtb_worker::{AXTB_LICENSE, AXTB_REV, AXTB_SOURCE, AXTB_VERSION};
        assert_eq!(lines.next(), Some(format!("xTB: included (axtb {AXTB_VERSION}, {AXTB_LICENSE}, source {AXTB_SOURCE}/tree/{AXTB_REV})").as_str()));
    }
    #[cfg(not(feature = "xtb"))]
    assert_eq!(lines.next(), Some("xTB: not included in this build"));
    assert_eq!(lines.next(), None);
    assert!(out.ends_with('\n'));
    assert!(err.is_empty());
    let (code, out, err) = call(&["--version", "x"]).await;
    assert_eq!(code, USAGE);
    assert!(out.is_empty());
    assert_eq!(err, "reshiki: --version takes no arguments\n");
}

#[test]
fn render_orbital_parses_defaults_and_frontier_names() {
    use args::OrbitalInput;
    use reshiki_io::orbital_scene::{Pick, Theme};

    let Command::RenderOrbital(default) =
        parsed(&["render-orbital", "sample.RSK", "-o", "orbital.PNG"]).unwrap()
    else {
        panic!("render-orbital command");
    };
    assert_eq!(
        default.input,
        OrbitalInput::Native {
            file: "sample.RSK".into(),
            result: None,
        }
    );
    assert_eq!(default.output, PathBuf::from("orbital.PNG"));
    assert_eq!(default.png_size, Some(1200));
    assert!(!default.force);
    assert_eq!(default.shown.orbital, Pick::Name("HOMO".into()));
    assert_eq!(default.shown.spin, None);
    assert_eq!(default.shown.iso, 0.05);
    assert!(matches!(default.view.theme, Theme::Light));
    assert_eq!(default.view.background, None);
    assert_eq!(default.view.rotation, None);
    for (name, pick) in [
        ("homo", Pick::Name("HOMO".into())),
        ("Lumo", Pick::Name("LUMO".into())),
        ("HOMO-1", Pick::Name("HOMO-1".into())),
        ("homo−2", Pick::Name("HOMO-2".into())),
        ("lumo+01", Pick::Name("LUMO+1".into())),
        ("HOMO−0", Pick::Name("HOMO".into())),
        ("1", Pick::Index(0)),
        ("11", Pick::Index(10)),
    ] {
        let Command::RenderOrbital(command) = parsed(&[
            "render-orbital",
            "sample.rsk",
            "--orbital",
            name,
            "-o",
            "orbital.svg",
        ])
        .unwrap() else {
            panic!("render-orbital command");
        };
        assert_eq!(command.shown.orbital, pick);
    }
}

#[cfg(not(feature = "desktop-lite"))]
#[test]
fn render_orbital_reuses_calc_options_for_xyz() {
    let settings = [
        "--method", "gxtb", "--charge", "-1", "--uhf", "1", "--alpb", "water",
    ];
    let Command::RenderOrbital(orbital) = parsed(
        &[
            &["render-orbital", "water.xyz", "-o", "homo.svg"][..],
            &settings,
        ]
        .concat(),
    )
    .unwrap() else {
        panic!("render-orbital command");
    };
    let Command::Calc(calc) =
        parsed(&[&["calc", "water.xyz", "--task", "orbitals"][..], &settings].concat()).unwrap()
    else {
        panic!("calc command");
    };
    assert_eq!(orbital.input, args::OrbitalInput::Xyz(Box::new(calc)));
}

#[test]
fn render_orbital_refuses_bad_options_at_parse_time() {
    for flags in [
        &["--orbital", "0"][..],
        &["--orbital", "HOMO+1"],
        &["--orbital", "LUMO-1"],
        &["--orbital", "HOMO--1"],
        &["--orbital", "HOMO-"],
        &["--orbital", "-3"],
        &["--spin", "gamma"],
        &["--iso", "bad"],
        &["--iso", "0.5"],
        &["--iso", "NaN"],
        &["--rotation", "0,0,0,0"],
        &["--rotation", "inf,0,0,0"],
        &["--result", "-1"],
        &["--rotation", "1,0,0"],
        &["--rotation", "1,0,0,0,0"],
        &["--theme", "blue"],
        &["--background", "#123"],
        &["--background", "#abcdef0"],
        &["--size", "0"],
        &["--size", "-1"],
        &["--size", "4097"],
        &["--orbital"],
    ] {
        let tokens = [
            &["render-orbital", "sample.rsk", "-o", "orbital.svg"][..],
            flags,
        ]
        .concat();
        assert!(parsed(&tokens).is_err(), "{tokens:?}");
    }
    #[cfg(not(feature = "desktop-lite"))]
    for (flag, value) in [
        ("--method", "gfn2"),
        ("--charge", "0"),
        ("--uhf", "0"),
        ("--alpb", "water"),
    ] {
        assert_eq!(
            parsed(&[
                "render-orbital",
                "sample.rsk",
                "-o",
                "orbital.svg",
                flag,
                value
            ]),
            Err(format!("{flag} is only for .xyz input"))
        );
    }
    for tokens in [
        &["render-orbital", "sample.rsk"][..],
        &["render-orbital", "sample.rsk", "-o", "-"],
        &["render-orbital", "sample.rsk", "-o", "orbital.pdf"],
        &["render-orbital", "sample.cube", "-o", "orbital.svg"],
        &[
            "render-orbital",
            "water.xyz",
            "-o",
            "orbital.svg",
            "--result",
            "0",
        ],
        &[
            "render-orbital",
            "water.xyz",
            "-o",
            "orbital.svg",
            "--method",
            "gfnff",
        ],
    ] {
        assert!(parsed(tokens).is_err(), "{tokens:?}");
    }
}

const BUTADIENE_RSK: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/crates/io/tests/fixtures/orbital-scene/butadiene.rsk"
);

#[tokio::test]
async fn render_orbital_renders_stored_rows_to_svg_and_png() {
    let dir = tempfile::tempdir().unwrap();
    let svg = dir.path().join("homo.svg");
    let svg_path = svg.to_str().unwrap();
    let tokens = ["render-orbital", BUTADIENE_RSK, "-o", svg_path];
    let (code, out, err) = call(&tokens).await;
    assert_eq!(code, SUCCESS, "{err}");
    assert!(err.is_empty(), "{err}");
    assert_eq!(out.lines().count(), 1);
    let info: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(info["file"], svg_path);
    assert_eq!(info["orbital"], "HOMO");
    assert!(info["spin"].is_null());
    assert!(info["energy_ev"].is_number());
    assert_eq!(info["iso"], 0.05);
    assert_eq!(info["recomputed"], false);
    assert_eq!(info["near_degenerate"], false);
    let svg = std::fs::read_to_string(&svg).unwrap();
    assert!(svg.starts_with("<svg"));
    assert!(svg.matches("<path ").count() > 100);
    assert!(!svg.contains("<rect"));

    let (code, out, err) = call(&tokens).await;
    assert_eq!(code, FAILURE);
    assert!(out.is_empty());
    assert!(err.contains("pass --force to replace"), "{err}");
    let (code, _, err) = call(&[tokens.as_slice(), &["--force", "--iso", "0.004"]].concat()).await;
    assert_eq!(code, USAGE);
    assert!(
        err.contains("--iso must be a number from 0.005 to 0.2"),
        "{err}"
    );

    let png = dir.path().join("homo.png");
    let (code, out, err) = call(&[
        "render-orbital",
        BUTADIENE_RSK,
        "-o",
        png.to_str().unwrap(),
        "--orbital",
        "11",
        "--size",
        "192",
        "--theme",
        "dark",
        "--rotation",
        "1,1,0,0",
        "--background",
        "#112233",
        "--result",
        "0",
    ])
    .await;
    assert_eq!(code, SUCCESS, "{err}");
    let numeric: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(numeric["orbital"], "HOMO");
    assert_eq!(numeric["energy_ev"], info["energy_ev"]);
    let png = image::open(png).unwrap().to_rgba8();
    assert_eq!(png.dimensions(), (192, 192));
    assert_eq!(png.get_pixel(0, 0).0, [0x11, 0x22, 0x33, 0xff]);
}

/// Both refusals come before the xTB run, so an unread XYZ never reaches it.
#[tokio::test]
async fn render_orbital_checks_options_and_the_output_folder_first() {
    let dir = tempfile::tempdir().unwrap();
    let missing = dir.path().join("missing").join("orbital.svg");
    let (code, out, err) = call(&[
        "render-orbital",
        "unread.xyz",
        "-o",
        missing.to_str().unwrap(),
    ])
    .await;
    assert_eq!(code, FAILURE);
    assert!(out.is_empty());
    assert!(err.contains("missing is not a directory"), "{err}");
    let output = dir.path().join("orbital.svg");
    let (code, _, err) = call(&[
        "render-orbital",
        "unread.xyz",
        "-o",
        output.to_str().unwrap(),
        "--iso",
        "0.5",
    ])
    .await;
    assert_eq!(code, USAGE);
    assert!(
        err.contains("--iso must be a number from 0.005 to 0.2"),
        "{err}"
    );
}

#[tokio::test]
async fn render_orbital_prefers_a_result_with_rows_and_names_orbitals_as_the_flag_does() {
    let dir = tempfile::tempdir().unwrap();
    let mut doc =
        crate::document::Document::from_native_file(&std::fs::read(BUTADIENE_RSK).unwrap())
            .unwrap();
    // A light result without rows ahead of the full one.
    let full = &doc.science.results[0];
    let light = reshiki_model::science::Stored::new(
        full.attachment,
        false,
        std::sync::Arc::new(full.result.light(&[])),
    );
    doc.science.results.insert(0, light);
    let file = dir.path().join("two.rsk");
    std::fs::write(&file, doc.file_json().unwrap()).unwrap();
    let file = file.to_str().unwrap();
    let output = dir.path().join("orbital.svg");
    let output = output.to_str().unwrap();

    let (code, out, err) =
        call(&["render-orbital", file, "-o", output, "--orbital", "lumo+0"]).await;
    assert_eq!(code, SUCCESS, "{err}");
    let info: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(info["orbital"], "LUMO");
    assert_eq!(info["recomputed"], false);

    let (code, _, err) = call(&[
        "render-orbital",
        file,
        "-o",
        output,
        "--force",
        "--spin",
        "beta",
    ])
    .await;
    assert_eq!(code, FAILURE);
    assert!(err.contains("no separate beta orbitals"), "{err}");
}

/// A result with rows that cannot be drawn is reported, never swapped for
/// another molecule's light result. In memory: files refuse such a geometry.
#[test]
fn render_orbital_reports_the_default_result_it_cannot_draw() {
    use reshiki_model::science::Stored;
    use std::sync::Arc;

    let mut doc =
        crate::document::Document::from_native_file(&std::fs::read(BUTADIENE_RSK).unwrap())
            .unwrap();
    let full = doc.science.results[0].clone();
    let mut bad = crate::qcdata::Frame::clone(doc.science.frame(&full.result.frame).unwrap());
    bad.numbers[0] = 0;
    let mut rows = crate::qcdata::CalcResult::clone(&full.result);
    rows.frame = bad.hash();
    doc.science.frames.push(Arc::new(bad));
    let light = Arc::new(full.result.light(&[]));
    doc.science.results = vec![
        Stored::new(full.attachment, false, light),
        Stored::new(full.attachment, true, Arc::new(rows)),
    ];
    let Err(reshiki_io::orbital_scene::Problem::Failed(error)) =
        super::render_orbital::open(&doc, None)
    else {
        panic!("the undrawable result with rows was replaced");
    };
    assert!(error.contains("geometry cannot be drawn"), "{error}");
    // Without rows anywhere, the first canonical result is taken.
    doc.science.results.truncate(1);
    assert_eq!(
        super::render_orbital::open(&doc, None)
            .unwrap()
            .info()
            .result,
        0
    );
}

#[cfg(not(feature = "xtb"))]
#[tokio::test]
async fn render_orbital_reports_when_xtb_is_needed() {
    let dir = tempfile::tempdir().unwrap();
    let light = dir.path().join("light.rsk");
    let mut doc =
        crate::document::Document::from_native_file(&std::fs::read(BUTADIENE_RSK).unwrap())
            .unwrap();
    assert_eq!(doc.science.make_lighter_with_pins(&Default::default()), 1);
    std::fs::write(&light, doc.file_json().unwrap()).unwrap();
    let output = dir.path().join("orbital.svg");
    for (file, expected) in [
        (light.to_str().unwrap(), "Appearance → Pin to model"),
        ("unread.xyz", "requires xTB"),
    ] {
        let (code, out, err) =
            call(&["render-orbital", file, "-o", output.to_str().unwrap()]).await;
        assert_eq!(code, FAILURE);
        assert!(out.is_empty());
        assert!(err.contains(expected), "{err}");
        assert!(err.contains("xTB is not included"), "{err}");
        assert!(!output.exists());
    }
}

#[test]
fn calc_parses_its_default_task_compatibility_flags_and_optional_settings() {
    assert_eq!(
        parsed(&["calc", "--energy", "water.xyz"]),
        Ok(Command::Calc(Calc {
            file: "water.xyz".into(),
            task: CalcTask::Energy,
            method: Method::Gfn2,
            gradient: false,
            bond_orders: false,
            charge: 0,
            uhf: None,
            conventions: Conventions::Axtb,
            solvent: None,
            scf: None,
            thermo_temperature_k: None,
            threads: None,
            cube: None,
            localize: false,
        }))
    );
    assert_eq!(
        parsed(&[
            "calc",
            "--gradient",
            "--charge",
            "-1",
            "water.XYZ",
            "--uhf",
            "1",
            "--conventions",
            "xtb-6.8",
            "--energy"
        ]),
        Ok(Command::Calc(Calc {
            file: "water.XYZ".into(),
            task: CalcTask::Energy,
            method: Method::Gfn2,
            gradient: true,
            bond_orders: false,
            charge: -1,
            uhf: Some(1),
            conventions: Conventions::Xtb68,
            solvent: None,
            scf: None,
            thermo_temperature_k: None,
            threads: None,
            cube: None,
            localize: false,
        }))
    );
    assert_eq!(
        parsed(&[
            "calc",
            "--energy",
            "--conventions",
            "axtb",
            "--",
            "-water.xyz"
        ]),
        Ok(Command::Calc(Calc {
            file: "-water.xyz".into(),
            task: CalcTask::Energy,
            method: Method::Gfn2,
            gradient: false,
            bond_orders: false,
            charge: 0,
            uhf: None,
            conventions: Conventions::Axtb,
            solvent: None,
            scf: None,
            thermo_temperature_k: None,
            threads: None,
            cube: None,
            localize: false,
        }))
    );
    for tokens in [
        vec!["calc"],
        vec!["calc", "--energy"],
        vec!["calc", "--energy", "-"],
        vec!["calc", "--energy", "water.mol"],
        vec!["calc", "--energy", "a.xyz", "b.xyz"],
        vec!["calc", "--energy", "--energy", "water.xyz"],
        vec!["calc", "--energy", "--charge", "2147483648", "water.xyz"],
        vec!["calc", "--energy", "--charge", "1.5", "water.xyz"],
        vec!["calc", "--energy", "--uhf", "-1", "water.xyz"],
        vec!["calc", "--energy", "--uhf", "4294967296", "water.xyz"],
        vec!["calc", "--energy", "--uhf", "1.5", "water.xyz"],
        vec!["calc", "--energy", "--charge"],
        vec!["calc", "--energy", "--uhf"],
        vec!["calc", "--energy", "--from", "xyz", "water.xyz"],
    ] {
        assert!(parsed(&tokens).is_err(), "{tokens:?}");
    }
}

#[test]
fn calc_parses_tasks_solvent_and_a_repeatable_scf_ladder() {
    let Command::Calc(default) = parsed(&["calc", "water.xyz"]).unwrap() else {
        panic!("calc command");
    };
    assert_eq!(default.task, CalcTask::Energy);
    assert_eq!(default.method, Method::Gfn2);
    assert!(!default.gradient);
    for (name, task) in [
        ("energy", CalcTask::Energy),
        ("gradient", CalcTask::Gradient),
        ("hessian", CalcTask::Hessian),
        ("orbitals", CalcTask::Orbitals),
    ] {
        let Command::Calc(command) = parsed(&["calc", "--task", name, "water.xyz"]).unwrap() else {
            panic!("calc command");
        };
        assert_eq!(command.task, task);
    }
    let Command::Calc(command) = parsed(&[
        "calc",
        "--task",
        "orbitals",
        "--method",
        "gxtb",
        "--gbsa",
        "water",
        "--solvent-correction",
        "gfn2",
        "--etemp",
        "0",
        "--accuracy",
        "0.5",
        "--max-iter",
        "50",
        "--scf-retry",
        "300:100",
        "--scf-retry",
        "1000",
        "--threads",
        "4",
        "--gradient",
        "--wbo",
        "water.xyz",
    ])
    .unwrap() else {
        panic!("calc command");
    };
    assert_eq!(command.task, CalcTask::Orbitals);
    assert_eq!(command.method, Method::Gxtb);
    assert_eq!(
        command.solvent,
        Some(Solvent {
            model: SolventModel::Gbsa,
            name: "water".into(),
            state: SolvationState::Gsolv,
            correction: Some(SolventCorrection::Gfn2),
        })
    );
    assert_eq!(
        command.scf,
        Some(ScfSettings {
            accuracy: Some(0.5),
            electronic_temperature_k: Some(0.0),
            max_iterations: Some(50),
            retries: vec![
                ScfRetry {
                    electronic_temperature_k: Some(300.0),
                    max_iterations: Some(100)
                },
                ScfRetry {
                    electronic_temperature_k: Some(1000.0),
                    max_iterations: None
                },
            ],
        })
    );
    assert!(command.gradient && command.bond_orders);
    assert_eq!(command.threads, Some(4));
    assert!(parsed(&["calc", "--etemp", "300", "--scf-retry", "300", "water.xyz"]).is_ok());
}

#[test]
fn calc_parses_thermo_temperature_only_for_hessian() {
    let hessian = |value| {
        parsed(&[
            "calc",
            "--task",
            "hessian",
            "--thermo-temperature",
            value,
            "water.xyz",
        ])
    };
    for (value, kelvin) in [("350.5", 350.5), ("10000", 10_000.0)] {
        let Command::Calc(command) = hessian(value).unwrap() else {
            panic!("calc command");
        };
        assert_eq!(command.thermo_temperature_k, Some(kelvin));
    }
    assert_eq!(
        parsed(&["calc", "--thermo-temperature", "350.5", "water.xyz"]),
        Err("--thermo-temperature needs --task hessian".into())
    );
    for value in ["0", "-1", "NaN", "inf", "10001"] {
        assert!(hessian(value).is_err(), "{value}");
    }
}

#[test]
fn calc_allows_lower_retry_temperatures_when_etemp_is_omitted() {
    let Command::Calc(command) = parsed(&[
        "calc",
        "--scf-retry",
        "0",
        "--scf-retry",
        "299:100",
        "water.xyz",
    ])
    .unwrap() else {
        panic!("calc command");
    };
    assert_eq!(
        command.scf,
        Some(ScfSettings {
            accuracy: None,
            electronic_temperature_k: None,
            max_iterations: None,
            retries: vec![
                ScfRetry {
                    electronic_temperature_k: Some(0.0),
                    max_iterations: None,
                },
                ScfRetry {
                    electronic_temperature_k: Some(299.0),
                    max_iterations: Some(100),
                },
            ],
        })
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn calc_rejects_retries_below_explicit_etemp_before_io() {
    for options in [
        vec!["--etemp", "1000", "--scf-retry", "300"],
        vec!["--scf-retry", "300:100", "--etemp", "1000"],
        vec![
            "--etemp",
            "1000",
            "--scf-retry",
            "2000",
            "--scf-retry",
            "300",
        ],
    ] {
        let mut tokens = vec!["calc", "unread.xyz"];
        tokens.extend(options);
        let (code, out, err) = call(&tokens).await;
        assert_eq!(code, USAGE, "{tokens:?}");
        assert!(out.is_empty());
        assert_eq!(
            err,
            "reshiki: --scf-retry temperature must be at least the explicit --etemp\n"
        );
    }
}

#[test]
fn calc_localizes_only_the_orbitals_task() {
    let localize = |tokens: &[&str]| match parsed(tokens) {
        Ok(Command::Calc(calc)) => Ok(calc.localize),
        Ok(other) => panic!("{other:?}"),
        Err(error) => Err(error),
    };
    assert_eq!(
        localize(&["calc", "--task", "orbitals", "w.xyz"]),
        Ok(false)
    );
    assert_eq!(
        localize(&["calc", "--task", "orbitals", "--localize", "ibo", "w.xyz"]),
        Ok(true)
    );
    for (tokens, error) in [
        (
            &["calc", "--localize", "ibo", "w.xyz"][..],
            "--localize needs --task orbitals",
        ),
        (
            &["calc", "--task", "orbitals", "--localize", "boys", "w.xyz"],
            "--localize must be ibo",
        ),
    ] {
        assert_eq!(localize(tokens), Err(error.into()), "{tokens:?}");
    }
}

#[test]
fn calc_writes_cubes_only_for_the_orbitals_task() {
    let cube = |tokens: &[&str]| match parsed(tokens) {
        Ok(Command::Calc(calc)) => Ok(calc.cube),
        Ok(other) => panic!("{other:?}"),
        Err(error) => Err(error),
    };
    assert_eq!(
        cube(&["calc", "--task", "orbitals", "--cube", "out", "w.xyz"]),
        Ok(Some(CubeRequest {
            dir: "out".into(),
            orbitals: vec!["HOMO".into(), "LUMO".into()],
            spacing: None,
            esp: false,
        }))
    );
    // Without --threads the SCF keeps one thread and the cubes use every CPU.
    let Ok(Command::Calc(calc)) = parsed(&[
        "calc", "--task", "orbitals", "--cube", "out", "--esp", "w.xyz",
    ]) else {
        panic!("calc command");
    };
    assert_eq!(calc.threads, None);
    // --esp alone writes only the density and potential; named orbitals still come.
    assert_eq!(
        cube(&[
            "calc", "--task", "orbitals", "--cube", "out", "--esp", "w.xyz"
        ]),
        Ok(Some(CubeRequest {
            dir: "out".into(),
            orbitals: vec![],
            spacing: None,
            esp: true,
        }))
    );
    assert_eq!(
        cube(&[
            "calc",
            "--method",
            "gxtb",
            "--task",
            "orbitals",
            "--cube",
            "out",
            "--esp",
            "--orbitals",
            "HOMO",
            "w.xyz",
        ])
        .map(|cube| cube.map(|cube| (cube.orbitals, cube.esp))),
        Ok(Some((vec!["HOMO".into()], true)))
    );
    assert_eq!(
        cube(&[
            "calc",
            "--task",
            "orbitals",
            "--cube",
            "out",
            "--orbitals",
            "HOMO−1, 007,lumo+02",
            "--spacing",
            "0.4",
            "w.xyz",
        ]),
        Ok(Some(CubeRequest {
            dir: "out".into(),
            // The app's U+2212 minus, as copied from it, becomes an ASCII minus,
            // and leading zeros go.
            orbitals: vec!["HOMO-1".into(), "7".into(), "lumo+2".into()],
            spacing: Some(0.4),
            esp: false,
        }))
    );
    for (tokens, error) in [
        (
            &["calc", "--cube", "out", "w.xyz"][..],
            "--cube needs --task orbitals",
        ),
        (
            &["calc", "--task", "orbitals", "--orbitals", "HOMO", "w.xyz"],
            "--orbitals, --spacing and --esp need --cube DIR",
        ),
        (
            &["calc", "--task", "orbitals", "--esp", "w.xyz"],
            "--orbitals, --spacing and --esp need --cube DIR",
        ),
        (
            &[
                "calc", "--method", "gfnff", "--task", "orbitals", "--cube", "out", "--esp",
                "w.xyz",
            ],
            "--esp needs --method gfn2 or gxtb; GFN-FF has no electron density",
        ),
        (
            &[
                "calc",
                "--task",
                "orbitals",
                "--cube",
                "out",
                "--spacing",
                "2",
                "w.xyz",
            ],
            "--spacing must be from 0.05 to 1 bohr",
        ),
        (
            &[
                "calc",
                "--task",
                "orbitals",
                "--cube",
                "out",
                "--orbitals",
                "HOMO,",
                "w.xyz",
            ],
            "--orbitals must be a comma-separated list such as HOMO,LUMO+1,7",
        ),
        (
            &[
                "calc",
                "--task",
                "orbitals",
                "--cube",
                "out",
                "--orbitals",
                "HOMO+1",
                "w.xyz",
            ],
            "--orbitals must be a comma-separated list such as HOMO,LUMO+1,7",
        ),
        (
            &[
                "calc",
                "--task",
                "orbitals",
                "--cube",
                "out",
                "--orbitals",
                "LUMO-1",
                "w.xyz",
            ],
            "--orbitals must be a comma-separated list such as HOMO,LUMO+1,7",
        ),
        (
            &[
                "calc",
                "--task",
                "orbitals",
                "--cube",
                "out",
                "--orbitals",
                "homo-0",
                "w.xyz",
            ],
            "--orbitals must be a comma-separated list such as HOMO,LUMO+1,7",
        ),
        (
            &[
                "calc",
                "--task",
                "orbitals",
                "--cube",
                "out",
                "--orbitals",
                "4294967296",
                "w.xyz",
            ],
            "--orbitals must be a comma-separated list such as HOMO,LUMO+1,7",
        ),
        (
            &[
                "calc",
                "--task",
                "orbitals",
                "--cube",
                "out",
                "--orbitals",
                "0",
                "w.xyz",
            ],
            "--orbitals must be a comma-separated list such as HOMO,LUMO+1,7",
        ),
        (
            &[
                "calc",
                "--task",
                "orbitals",
                "--cube",
                "out",
                "--orbitals",
                "HOMO 1",
                "w.xyz",
            ],
            "--orbitals must be a comma-separated list such as HOMO,LUMO+1,7",
        ),
        (
            &[
                "calc",
                "--task",
                "orbitals",
                "--cube",
                "out",
                "--orbitals",
                "SOMO",
                "w.xyz",
            ],
            "--orbitals must be a comma-separated list such as HOMO,LUMO+1,7",
        ),
    ] {
        assert_eq!(cube(tokens), Err(error.into()), "{tokens:?}");
    }
}

#[test]
fn calc_rejects_invalid_task_solvent_and_scf_syntax() {
    for options in [
        vec!["--task", "optimize"],
        vec!["--method", "gxtb-v1.1"],
        vec!["--alpb", "water", "--gbsa", "water"],
        vec!["--alpb", ""],
        vec!["--solvent-correction", "gfn2"],
        vec!["--alpb", "water", "--solvent-correction", "gxtb"],
        vec!["--etemp", "-1"],
        vec!["--etemp", "NaN"],
        vec!["--accuracy", "0"],
        vec!["--accuracy", "inf"],
        vec!["--max-iter", "0"],
        vec!["--max-iter", "1.5"],
        vec!["--scf-retry", ""],
        vec!["--scf-retry", "300:"],
        vec!["--scf-retry", "300:1:2"],
        vec!["--threads", "0"],
        vec!["--threads", "65"],
        vec!["--method", "gfn2", "--method", "gfnff"],
        vec!["--wbo", "--wbo"],
    ] {
        let mut tokens = vec!["calc", "water.xyz"];
        tokens.extend(options);
        assert!(parsed(&tokens).is_err(), "{tokens:?}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn calc_conventions_usage_errors() {
    for (options, expected) in [
        (
            &["--conventions", "xtb"][..],
            "--conventions must be axtb or xtb-6.8",
        ),
        (&["--conventions"][..], "--conventions needs a value"),
        (
            &["--conventions", "axtb", "--conventions", "xtb-6.8"][..],
            "--conventions given more than once",
        ),
    ] {
        let mut tokens = vec!["calc", "--energy", "water.xyz"];
        tokens.extend_from_slice(options);
        let (code, out, err) = call(&tokens).await;
        assert_eq!(code, USAGE);
        assert!(out.is_empty());
        assert_eq!(err, format!("reshiki: {expected}\n"));
    }
}

#[test]
fn calc_is_an_explicit_cli_only_exception_to_mcp_parity() {
    let spec = commands::find("calc").unwrap();
    assert!(spec.tools.is_empty());
    let catalog = reshiki_agent::ops::catalog::catalog_json();
    assert!(
        !catalog
            .as_array()
            .unwrap()
            .iter()
            .any(|tool| tool["name"] == "calc")
    );
    assert!(help(Some(spec)).contains("See docs/xtb-worker.md (Command line)"));
    assert!(include_str!("../../docs/xtb-worker.md").contains("`calc` is a CLI-only command."));
}

#[cfg(not(feature = "xtb"))]
#[tokio::test(flavor = "multi_thread")]
async fn calc_without_xtb_reports_unavailability_and_no_stdout() {
    let (code, out, err) = call(&["calc", "--energy", "--gradient", "unread.xyz"]).await;
    assert_eq!(code, FAILURE);
    assert!(out.is_empty());
    assert_eq!(err, "reshiki: xTB is not included in this build\n");
}

#[test]
fn ts_orbmol_selects_one_worker_and_rejects_electronic_settings() {
    let args = [
        "ts",
        "--reactant",
        "a.xyz",
        "--product",
        "b.xyz",
        "--method",
        "orbmol-v2",
    ];
    let Command::Ts(ts) = parsed(&[&args[..], &["--device", "cpu"]].concat()).unwrap() else {
        panic!()
    };
    assert_eq!(ts.method, Method::Mlip);
    assert_eq!(ts.device, reshiki_xtb_worker::protocol::MlipDevice::Cpu);
    assert_eq!(ts.workers, 1);
    for extra in [
        ["--alpb", "water"],
        ["--gbsa", "water"],
        ["--etemp", "300"],
        ["--scf-retry", "400"],
        ["--max-iter", "10"],
    ] {
        assert!(parsed(&[&args[..], &extra].concat()).is_err());
    }
    assert!(parsed(&[&args[..5], &["--device", "gpu"]].concat()).is_err());
}

#[test]
fn ts_parses_mapped_endpoints_and_defaults() {
    let cpus = std::thread::available_parallelism().map_or(1, std::num::NonZeroUsize::get);
    let expected = Ts {
        device: reshiki_xtb_worker::protocol::MlipDevice::Auto,
        method: Method::Gfn2,
        refine: None,
        ts: None,
        from: None,
        reactant: Some("r.xyz".into()),
        product: Some("p.xyz".into()),
        form: Vec::new(),
        break_: Vec::new(),
        charge: 0,
        charge_explicit: false,
        uhf: None,
        solvent: None,
        scf: None,
        images: 15,
        workers: 4.min(cpus),
        remap_hydrogens: false,
        keep_endpoints: false,
        out_dir: None,
        json: None,
    };
    assert_eq!(
        parsed(&["ts", "--reactant", "r.xyz", "--product", "p.xyz"]),
        Ok(Command::Ts(expected)),
    );
    let Command::Ts(command) = parsed(&[
        "ts",
        "--reactant",
        "r.xyz",
        "--product",
        "p.xyz",
        "--images",
        "5",
    ])
    .unwrap() else {
        panic!("ts command");
    };
    assert_eq!(command.workers, 3.min(cpus));
}

#[test]
fn ts_shares_calc_scf_option_parsing() {
    let flags = [
        "--etemp",
        "500",
        "--max-iter",
        "200",
        "--scf-retry",
        "1000:750",
        "--scf-retry",
        "3000",
    ];
    let paths = ["ts", "--reactant", "r.xyz", "--product", "p.xyz"];
    let Command::Ts(ts) = parsed(&[paths.as_slice(), flags.as_slice()].concat()).unwrap() else {
        panic!("expected ts command");
    };
    let Command::Calc(calc) =
        parsed(&[["calc"].as_slice(), &flags, &["water.xyz"]].concat()).unwrap()
    else {
        panic!("expected calc command");
    };
    assert_eq!(ts.scf, calc.scf);
    for invalid in [
        &["--etemp", "NaN"][..],
        &["--max-iter", "0"],
        &["--scf-retry", "3000:"],
        &["--etemp", "1000", "--scf-retry", "500"],
    ] {
        assert_eq!(
            parsed(&[paths.as_slice(), invalid].concat()).unwrap_err(),
            parsed(&[["calc"].as_slice(), invalid, &["water.xyz"]].concat()).unwrap_err(),
        );
    }
}

#[test]
fn ts_selects_one_method_and_accepts_both_refinement_inputs() {
    for (method, expected) in [("gfn2", Method::Gfn2), ("gxtb", Method::Gxtb)] {
        let Command::Ts(command) = parsed(&[
            "ts",
            "--method",
            method,
            "--reactant",
            "r.xyz",
            "--product",
            "p.xyz",
        ])
        .unwrap() else {
            panic!("ts command")
        };
        assert_eq!(command.method, expected);
        assert_eq!(command.target_method(), expected);
    }
    for endpoints in [
        &[
            "--ts",
            "ts.xyz",
            "--reactant",
            "r.xyz",
            "--product",
            "p.xyz",
        ][..],
        &["--ts", "ts.xyz", "--reactant", "r.xyz", "--form", "1-2"],
        &["--from", "previous"],
        &["--from", "previous", "--charge", "-1", "--uhf", "1"],
    ] {
        let Command::Ts(command) =
            parsed(&[&["ts", "--refine", "gxtb"], endpoints].concat()).unwrap()
        else {
            panic!("ts command")
        };
        assert_eq!(command.refine, Some(Method::Gxtb));
        assert_eq!(command.target_method(), Method::Gxtb);
    }
}

#[test]
fn ts_rejects_ambiguous_refinement_and_source_overrides() {
    for options in [
        &["--refine", "gfn2", "--from", "previous"][..],
        &["--refine", "gxtb"],
        &["--from", "previous"],
        &["--ts", "ts.xyz"],
        &["--refine", "gxtb", "--from", "previous", "--ts", "ts.xyz"],
        &["--refine", "gxtb", "--from", "previous", "--method", "gfn2"],
        &[
            "--refine",
            "gxtb",
            "--from",
            "previous",
            "--reactant",
            "r.xyz",
        ],
        &["--refine", "gxtb", "--from", "previous", "--form", "1-2"],
        &[
            "--refine",
            "gxtb",
            "--ts",
            "ts.xyz",
            "--reactant",
            "r.xyz",
            "--product",
            "p.xyz",
            "--keep-endpoints",
        ],
        &[
            "--refine",
            "gxtb",
            "--ts",
            "ts.xyz",
            "--reactant",
            "r.xyz",
            "--product",
            "p.xyz",
            "--remap-hydrogens",
        ],
    ] {
        assert!(parsed(&[&["ts"], options].concat()).is_err(), "{options:?}");
    }
}

#[test]
fn ts_parses_repeatable_bond_edits_and_output_paths() {
    assert_eq!(
        parsed(&[
            "ts",
            "--product",
            "p.xyz",
            "--form",
            "3-7",
            "--form",
            "5-3",
            "--break",
            "1-3",
            "--break",
            "3-2",
            "--charge",
            "-1",
            "--uhf",
            "2",
            "--images",
            "24",
            "--workers",
            "8",
            "--keep-endpoints",
            "--out-dir",
            "results",
            "--json",
            "report.json",
        ]),
        Ok(Command::Ts(Ts {
            device: reshiki_xtb_worker::protocol::MlipDevice::Auto,
            method: Method::Gfn2,
            refine: None,
            ts: None,
            from: None,
            reactant: None,
            product: Some("p.xyz".into()),
            form: vec![(3, 7), (3, 5)],
            break_: vec![(1, 3), (2, 3)],
            charge: -1,
            charge_explicit: true,
            uhf: Some(2),
            solvent: None,
            scf: None,
            images: 24,
            workers: 8,
            remap_hydrogens: false,
            keep_endpoints: true,
            out_dir: Some("results".into()),
            json: Some("report.json".into()),
        })),
    );
    assert!(
        parsed(&[
            "ts",
            "--reactant",
            "r.xyz",
            "--break",
            "1-2",
            "--images",
            "5",
            "--workers",
            "8"
        ])
        .is_ok()
    );
}

#[test]
fn ts_rejects_hydrogen_remapping_with_explicit_bond_edits() {
    let message = "--remap-hydrogens requires two XYZ endpoints without --form or --break";
    for (endpoint, edit) in [("--reactant", "--form"), ("--product", "--break")] {
        assert_eq!(
            parsed(&["ts", endpoint, "end.xyz", edit, "1-2", "--remap-hydrogens"]),
            Err(message.into()),
        );
    }
    let Command::Ts(command) = parsed(&[
        "ts",
        "--reactant",
        "r.xyz",
        "--product",
        "p.xyz",
        "--remap-hydrogens",
    ])
    .unwrap() else {
        panic!("ts command");
    };
    assert!(command.remap_hydrogens);
}

#[test]
fn ts_rejects_invalid_options_and_endpoint_combinations() {
    for tokens in [
        &[][..],
        &["--form", "1-2"],
        &["--reactant", "r.xyz"],
        &["--product", "p.xyz"],
        &["--reactant", "r.xyz", "--product", "p.xyz", "--form", "1-2"],
        &[
            "--reactant",
            "r.xyz",
            "--product",
            "p.xyz",
            "--break",
            "1-2",
        ],
        &["--reactant", "r.xyz", "--form", "3-7", "--break", "7-3"],
        &["--reactant", "-", "--form", "1-2"],
        &["--reactant", "", "--form", "1-2"],
        &["r.xyz", "--product", "p.xyz", "--form", "1-2"],
    ] {
        assert!(parsed(&[&["ts"], tokens].concat()).is_err(), "{tokens:?}");
    }
    for pair in [
        "3:7", "3", "3-", "3--7", "3-7-2", "0-7", "3-0", "3-3", "+3-7", "3 -7", "3-X",
    ] {
        for flag in ["--form", "--break"] {
            assert!(
                parsed(&["ts", "--reactant", "r.xyz", flag, pair]).is_err(),
                "{flag} {pair}"
            );
        }
    }
    for options in [
        &["--images", "4"][..],
        &["--images", "25"],
        &["--images", "5.5"],
        &["--workers", "0"],
        &["--workers", "9"],
        &["--workers", "-1"],
        &["--charge", "2147483648"],
        &["--charge", "1.5"],
        &["--uhf", "-1"],
        &["--uhf", "4294967296"],
        &["--uhf", "1.5"],
        &["--uhf"],
        &["--reactant", "again.xyz"],
        &["--product", "again.xyz"],
        &["--json"],
        &["--json", "a", "--json", "b"],
        &["--keep-endpoints", "--keep-endpoints"],
        &["--out-dir", ""],
        &["--method", "gfnff"],
        &["--method", "gxtb", "--keep-endpoints"],
        &["--alpb", "seawater"],
        &["--alpb", ""],
        &["--alpb", "water", "--alpb", "water"],
        &["--gbsa", "water", "--alpb", "water"],
        &["--gbsa", "water", "--gbsa", "water"],
        &["--gbsa", "seawater"],
        &["--conventions", "xtb-6.8"],
    ] {
        let tokens = [
            &["ts", "--reactant", "r.xyz", "--product", "p.xyz"],
            options,
        ]
        .concat();
        assert!(parsed(&tokens).is_err(), "{options:?}");
    }
}

#[test]
fn ts_preserves_the_solvent_model_and_checks_its_name() {
    use crate::qcdata::SolventModel::{Alpb, Gbsa};
    let solvent = |name: &str| {
        parsed(&[
            "ts",
            "--reactant",
            "r.xyz",
            "--product",
            "p.xyz",
            "--alpb",
            name,
        ])
        .map(|command| match command {
            Command::Ts(ts) => ts.solvent,
            _ => panic!("ts command"),
        })
    };
    // The Level block's spelling, whatever case the caller used.
    assert_eq!(solvent("WATER"), Ok(Some((Alpb, "water"))));
    assert_eq!(solvent("dmso"), Ok(Some((Alpb, "DMSO"))));
    for name in crate::science::SOLVENTS {
        assert_eq!(solvent(name), Ok(Some((Alpb, name))));
    }
    assert_eq!(
        solvent("octanol"),
        Err(
            "--alpb must be one of water, methanol, DMSO, chloroform, toluene, acetone, acetonitrile, THF, hexane"
                .into()
        )
    );
    let gbsa = parsed(&[
        "ts",
        "--reactant",
        "r.xyz",
        "--product",
        "p.xyz",
        "--gbsa",
        "water",
    ])
    .unwrap();
    let Command::Ts(ts) = gbsa else {
        panic!("ts command")
    };
    assert_eq!(ts.solvent, Some((Gbsa, "water")));
    let error = parsed(&["ts", "--rsk", "a.rsk", "--force", "--gbsa", "water"]).unwrap_err();
    assert!(error.contains("XYZ input"), "{error}");
}

#[cfg(feature = "xtb")]
#[test]
fn ts_opens_its_workers_with_the_app_level_solvent() {
    use crate::qcdata::SolventCorrection;
    for (method, correction) in [
        (&["--method", "gfn2"][..], None),
        (&["--method", "gxtb"], Some(SolventCorrection::Gfn2)),
    ] {
        let tokens = [
            &[
                "ts",
                "--reactant",
                "r.xyz",
                "--product",
                "p.xyz",
                "--alpb",
                "dmso",
                "--etemp",
                "400",
                "--max-iter",
                "500",
                "--scf-retry",
                "1200:900",
            ][..],
            method,
        ]
        .concat();
        let Ok(Command::Ts(command)) = parsed(&tokens) else {
            panic!("ts command");
        };
        let solvent = command.solvent().unwrap();
        // The worker sees exactly what the app's Level block opens.
        assert_eq!(
            solvent,
            reshiki_xtb_jobs::method::alpb(command.target_method().xtb_method(), "DMSO")
        );
        assert_eq!(solvent.name, "dmso");
        assert_eq!(solvent.model, crate::qcdata::SolventModel::Alpb);
        assert_eq!(solvent.correction, correction);
        let scf = command.scf.unwrap();
        assert_eq!(scf.electronic_temperature_k, Some(400.));
        assert_eq!(scf.max_iterations, Some(500));
        assert_eq!(scf.retries.len(), 1);
        assert_eq!(scf.retries[0].electronic_temperature_k, Some(1200.));
        assert_eq!(scf.retries[0].max_iterations, Some(900));
    }
}

#[cfg(feature = "xtb")]
#[tokio::test]
async fn ts_preflight_rejects_json_collisions_with_the_output_directory_and_its_files() {
    let temp = tempfile::tempdir().unwrap();
    let missing_xyz = temp.path().join("missing.xyz");
    let out_dir = temp.path().join("out");
    let structure = out_dir.join("ts.xyz");
    let candidate = out_dir.join("candidate.xyz");
    let candidate_hessian = out_dir.join("candidate.hess");
    let cases = [
        (out_dir.clone(), &out_dir),
        (temp.path().join("absent/../out"), &out_dir),
        (temp.path().join("absent/../out/ts.xyz"), &structure),
        (temp.path().join("absent/../out/candidate.xyz"), &candidate),
        (
            temp.path().join("absent/../out/candidate.hess"),
            &candidate_hessian,
        ),
    ];
    let mut results = Vec::new();
    for (json, target) in cases {
        let (code, out, err) = call_os(vec![
            "ts".into(),
            "--reactant".into(),
            missing_xyz.clone().into_os_string(),
            "--product".into(),
            missing_xyz.clone().into_os_string(),
            "--out-dir".into(),
            out_dir.clone().into_os_string(),
            "--json".into(),
            json.into_os_string(),
        ])
        .await;
        results.push((
            code,
            out,
            err,
            format!("--json and --out-dir both target {}", target.display()),
        ));
    }
    for (code, out, err, expected) in results {
        assert_eq!(code, FAILURE);
        assert!(out.is_empty());
        assert!(err.contains(&expected), "expected {expected}, got {err}");
    }
    assert!(!out_dir.exists());
}

#[test]
fn ts_is_cli_only() {
    let spec = commands::find("ts").unwrap();
    assert!(spec.tools.is_empty());
    assert!(
        reshiki_agent::ops::catalog::catalog_json()
            .as_array()
            .unwrap()
            .iter()
            .all(|tool| tool["name"] != "ts")
    );
}

#[cfg(not(feature = "xtb"))]
#[tokio::test]
async fn ts_without_xtb_reports_unavailability() {
    let (code, out, err) =
        call(&["ts", "--reactant", "unread.xyz", "--product", "unread.xyz"]).await;
    assert_eq!(code, FAILURE);
    assert!(out.is_empty());
    if cfg!(feature = "mlip") {
        assert!(err.contains("xTB is not included") && err.contains("--method orbmol-v2"));
    } else {
        assert_eq!(
            err,
            "reshiki: TS calculations are not included in this build\n"
        );
    }
}

#[test]
fn scheme_uses_the_drawing_level_and_requires_explicit_map_consent() {
    let base = ["scheme", "a.rsk", "-o", "profile.rsk"];
    let Command::Scheme(defaults) = parsed(&base).unwrap() else {
        panic!()
    };
    assert!(defaults.arrows.is_empty());
    assert!(!defaults.accept_proposed && !defaults.force && !defaults.energies_only);
    assert_eq!(
        (defaults.level.method, defaults.level.solvent),
        (None, None)
    );
    assert_eq!((defaults.threads, defaults.images), (1, 15));
    let Command::Scheme(selected) = parsed(&[
        "scheme",
        "--arrows",
        "19, 20",
        "a.rsk",
        "-o",
        "profile.rsk",
        "--force",
        "--method",
        "gxtb",
        "--solvent",
        "gas",
        "--unit",
        "kJ/mol",
        "--free-energy",
        "--images",
        "17",
        "--threads",
        "3",
        "--accept-proposed",
    ])
    .unwrap() else {
        panic!()
    };
    assert_eq!(selected.arrows, [19, 20]);
    assert!(selected.accept_proposed && selected.force && selected.free_energy);
    assert_eq!(selected.level.method, Some(crate::qcdata::XtbMethod::GXtb));
    assert_eq!(selected.level.solvent, Some(None));
    assert_eq!(selected.level.unit.label(), "kJ/mol");
    assert_eq!((selected.threads, selected.images), (3, 17));
    for extra in [
        &["--arrows", "19,0"][..],
        &["--arrows", "1,"],
        &["--arrows", "a"],
        &["--arrows", "1", "--arrows", "2"],
        &["--images", "9"],
        &["--threads", "0"],
        &["--threads", "65"],
        &["--unit", "J"],
        &["--energies-only", "--images", "17"],
        &["--arrows", "19,19"],
    ] {
        assert!(parsed(&[&base[..], extra].concat()).is_err(), "{extra:?}");
    }
    assert!(parsed(&["scheme", "a.rsk", "--force"]).is_err());
    assert!(parsed(&["scheme", "a.sdf", "-o", "b.rsk"]).is_err());
    assert!(parsed(&["scheme", "a.rsk", "-o", "b.json"]).is_err());
}

#[cfg(not(feature = "xtb"))]
#[tokio::test]
async fn scheme_without_xtb_reports_unavailability() {
    let (code, out, err) = call(&["scheme", "unread.rsk", "-o", "result.rsk"]).await;
    assert_eq!(code, FAILURE);
    assert!(out.is_empty());
    assert_eq!(err, "reshiki: xTB is not included in this build\n");
}

#[cfg(feature = "xtb")]
#[test]
fn ts_worker_failure_keeps_characterized_candidate_and_files() {
    ts::tests::worker_failure_keeps_characterized_candidate_and_files();
}

#[cfg(feature = "xtb")]
#[test]
fn ts_worker_count_disagreement_fails_with_diagnostics() {
    ts::tests::worker_count_disagreement_fails_with_diagnostics();
}

#[cfg(feature = "xtb")]
#[test]
fn ts_worker_hessian_uses_engine_masses_and_explicit_symmetry() {
    ts::tests::worker_hessian_uses_engine_masses_and_explicit_symmetry();
}

#[test]
fn calculate_parses_tool_defaults_and_all_tasks() {
    assert_eq!(
        parsed(&["calculate", "water.xyz"]),
        Ok(Command::Calculate(Calculate {
            file: "water.xyz".into(),
            task: "energy",
            method: "gfn2",
            charge: 0,
            uhf: 0,
            solvent: None,
            conventions: "axtb",
            electronic_temperature_k: None,
            accuracy: None,
            max_iterations: None,
            threads: None,
            convergence: None,
            fixed_atoms: None,
        }))
    );
    for task in ["energy", "optimize", "frequencies", "opt+freq"] {
        let Command::Calculate(command) =
            parsed(&["calculate", "--task", task, "water.XYZ"]).unwrap()
        else {
            panic!("calculate command");
        };
        assert_eq!(command.task, task);
    }
    for method in ["gfn2", "gxtb", "gfnff"] {
        let Command::Calculate(command) =
            parsed(&["calculate", "--method", method, "water.xyz"]).unwrap()
        else {
            panic!("calculate command");
        };
        assert_eq!(command.method, method);
    }
    assert!(parsed(&["calculate", "--", "-water.xyz"]).is_ok());
}

#[test]
fn calculate_parses_solvent_scf_and_optimization_settings() {
    assert_eq!(
        parsed(&[
            "calculate",
            "--task",
            "opt+freq",
            "--method",
            "gxtb",
            "--charge",
            "-1",
            "--uhf",
            "2",
            "--solvent",
            "water",
            "--conventions",
            "xtb-6.8",
            "--etemp",
            "0",
            "--accuracy",
            "0.5",
            "--max-iter",
            "400",
            "--threads",
            "4",
            "--convergence",
            "tight",
            "--fix",
            "3, 1",
            "water.xyz",
        ]),
        Ok(Command::Calculate(Calculate {
            file: "water.xyz".into(),
            task: "opt+freq",
            method: "gxtb",
            charge: -1,
            uhf: 2,
            solvent: Some("water".into()),
            conventions: "xtb-6.8",
            electronic_temperature_k: Some(0.0),
            accuracy: Some(0.5),
            max_iterations: Some(400),
            threads: Some(4),
            convergence: Some("tight"),
            fixed_atoms: Some(vec![3, 1]),
        }))
    );
}

#[test]
fn calculate_rejects_invalid_options_before_reading() {
    for options in [
        vec!["--task", "hessian"],
        vec!["--method", "gfn1"],
        vec!["--conventions", "xtb"],
        vec!["--charge", "2147483648"],
        vec!["--charge", "1.5"],
        vec!["--uhf", "-1"],
        vec!["--uhf", "4294967295"],
        vec!["--uhf", "1.5"],
        vec!["--solvent", " "],
        vec!["--etemp", "-1"],
        vec!["--etemp", "NaN"],
        vec!["--etemp", "inf"],
        vec!["--accuracy", "0"],
        vec!["--accuracy", "-1"],
        vec!["--accuracy", "NaN"],
        vec!["--max-iter", "0"],
        vec!["--max-iter", "1.5"],
        vec!["--threads", "0"],
        vec!["--threads", "65"],
        vec!["--convergence", "tight"],
        vec!["--fix", "1"],
        vec!["--task", "optimize", "--convergence", "loose"],
        vec!["--task", "optimize", "--fix", ""],
        vec!["--task", "optimize", "--fix", "0"],
        vec!["--task", "optimize", "--fix", "1,1"],
        vec!["--task", "optimize", "--fix", "1,"],
        vec!["--task", "optimize", "--fix", "-1,2"],
        vec!["--task", "optimize", "--fix", "1.5"],
        vec!["--task", "energy", "--task", "energy"],
        vec!["--gradient"],
        vec!["--scf-retry", "300"],
        vec!["--alpb", "water"],
    ] {
        let mut tokens = vec!["calculate", "unread.xyz"];
        tokens.extend_from_slice(&options);
        assert!(parsed(&tokens).is_err(), "{tokens:?}");
    }
    for tokens in [
        vec!["calculate"],
        vec!["calculate", "-"],
        vec!["calculate", "water.mol"],
        vec!["calculate", "water.xyz", "another.xyz"],
        vec!["calculate", "water.xyz", "--charge"],
    ] {
        assert!(parsed(&tokens).is_err(), "{tokens:?}");
    }
}

#[cfg(not(feature = "xtb"))]
#[tokio::test]
async fn calculate_without_xtb_reports_unavailability_before_reading() {
    let (code, out, err) = call(&["calculate", "unread.xyz"]).await;
    assert_eq!(code, FAILURE);
    assert!(out.is_empty());
    assert_eq!(err, "reshiki: xTB is not included in this build\n");
}

#[test]
fn read_output_parses_file_and_zero_based_job() {
    assert_eq!(
        parsed(&["read-output", "result.out"]),
        Ok(Command::ReadOutput(ReadOutput {
            file: "result.out".into(),
            job: None,
        }))
    );
    for job in [0, 2] {
        assert_eq!(
            parsed(&["read-output", "--job", &job.to_string(), "--", "-run.out"]),
            Ok(Command::ReadOutput(ReadOutput {
                file: "-run.out".into(),
                job: Some(job),
            }))
        );
    }
    for tokens in [
        vec!["read-output"],
        vec!["read-output", "-"],
        vec!["read-output", "a.out", "b.out"],
        vec!["read-output", "a.out", "--job"],
        vec!["read-output", "a.out", "--job", "-1"],
        vec!["read-output", "a.out", "--job", "0.5"],
        vec!["read-output", "a.out", "--job", "0", "--job", "1"],
        vec!["read-output", "a.out", "--from", "xyz"],
    ] {
        assert!(parsed(&tokens).is_err(), "{tokens:?}");
    }
}

#[tokio::test]
async fn read_output_prints_the_labelled_tool_value_and_selected_job_errors() {
    let directory = tempfile::tempdir().unwrap();
    let input = directory.path().join("water.xyz");
    std::fs::write(&input, WATER_XYZ).unwrap();
    let (code, out, err) = call(&["read-output", input.to_str().unwrap(), "--job", "0"]).await;
    assert_eq!(code, SUCCESS);
    assert_eq!(
        err,
        "reshiki: warning: Charge and spin are not recorded in XYZ; assumed neutral and the lowest spin state\n"
    );
    assert_eq!(out.lines().count(), 1);
    let result: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(result["experimental"], true);
    assert!(result["api"].is_object());
    assert_eq!(result["value"]["format"], "XYZ");
    assert_eq!(result["value"]["jobs"][0]["atoms"], 3);
    assert_eq!(result["value"]["job"]["index"], 0);
    assert_eq!(result["value"]["job"]["kind"], "geometry");
    assert!(
        result["value"]["job"]["xyz"]
            .as_str()
            .unwrap()
            .starts_with("3\n")
    );
    let (code, out, err) = call(&["read-output", input.to_str().unwrap(), "--job", "1"]).await;
    assert_eq!(code, FAILURE);
    assert!(out.is_empty());
    assert_eq!(
        err,
        "reshiki: error[invalid_arguments]: job 1 is out of range; the file has 1 jobs\n"
    );
}

#[tokio::test]
async fn read_output_returns_turbomole_geometry_and_reports_the_assumed_charge() {
    let (code, out, err) = call(&["read-output", "tests/fixtures/qc/reshiki/water.coord"]).await;
    assert_eq!(code, SUCCESS, "{err}");
    assert!(
        err.contains("neutral charge and the lowest spin state"),
        "{err}"
    );
    let result: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(result["value"]["format"], "Turbomole coord");
    assert_eq!(result["value"]["jobs"][0]["atoms"], 3);
    assert_eq!(result["value"]["job"]["kind"], "geometry");
}

#[tokio::test]
async fn read_output_bounds_file_bytes() {
    let directory = tempfile::tempdir().unwrap();
    let input = directory.path().join("large.out");
    let limit = Budgets::default().max_text_bytes;
    std::fs::File::create(&input)
        .unwrap()
        .set_len((limit + 1) as u64)
        .unwrap();
    let (code, out, err) = call(&["read-output", input.to_str().unwrap()]).await;
    assert_eq!(code, FAILURE);
    assert!(out.is_empty());
    assert_eq!(
        err,
        format!("reshiki: error: input exceeds max_text_bytes ({limit} bytes)\n")
    );
}

#[tokio::test]
async fn read_output_accepts_a_gaussian_log_with_a_non_utf8_byte() {
    let directory = tempfile::tempdir().unwrap();
    let input = directory.path().join("result.log");
    let mut log = include_bytes!("../../tests/fixtures/qc/pymatgen/H2O_gau_vib.out").to_vec();
    log.extend_from_slice(b"Date locale: f\xe9vrier\n");
    std::fs::write(&input, log).unwrap();
    let (code, out, err) = call(&["read-output", input.to_str().unwrap()]).await;
    assert_eq!(code, SUCCESS, "{err}");
    let result: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(result["value"]["program"], "Gaussian");
    assert_eq!(result["value"]["job"]["completion"], "normal");
}

#[test]
fn the_cli_adds_native_output_to_the_ops_export_formats() {
    assert_eq!(input_formats(), IMPORT_FORMATS);
    assert_eq!(output_formats(), [EXPORT_FORMATS, &["rsk"]].concat());
    assert_eq!(render_formats(), ["png", "svg"]);
}

#[test]
fn input_files_pick_the_format_the_app_picks() {
    for (extension, format) in [
        ("rsk", "reshiki"),
        ("RSK", "reshiki"),
        ("reshiki", "reshiki"),
        ("moruno", "reshiki"),
        ("mol", "mol"),
        ("MOL", "mol"),
        ("rxn", "rxn"),
        ("rsmi", "rsmi"),
        ("cdxml", "cdxml"),
        ("cdx", "cdx"),
        ("cds", "cdx"),
        ("CDS", "cdx"),
        ("inchi", "inchi"),
        ("smi", "smiles"),
        ("smiles", "smiles"),
        ("txt", "smiles"),
        ("", "smiles"),
    ] {
        assert_eq!(input_format(extension), format, "{extension:?}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn crystal_inputs_are_usage_errors_before_io() {
    let folder = tempfile::tempdir().unwrap();
    let output = folder.path().join("never-written.svg");
    // These paths deliberately do not exist: rejection must precede reading.
    for name in [
        "nacl.cif",
        "urea.CIF",
        "urea.pdb",
        "urea.ent",
        "rutile.vasp",
        "cell.poscar",
        "cell.contcar",
        "water.xyz",
        "cell.extxyz",
        "POSCAR",
        "CONTCAR",
        "poscar",
        "contcar",
        "POSCAR.relaxed",
        "CONTCAR.1",
    ] {
        for command in ["convert", "render", "analyze", "name"] {
            for automatic in [false, true] {
                let mut args = vec![OsString::from(command), folder.path().join(name).into()];
                if automatic {
                    args.extend([OsString::from("--from"), OsString::from("auto")]);
                }
                if !matches!(command, "analyze" | "name") {
                    args.extend([OsString::from("-o"), output.clone().into()]);
                }
                let (code, out, err) = call_os(args).await;
                assert_eq!(code, USAGE, "{command} {name}: {err}");
                assert!(out.is_empty(), "{out}");
                assert!(
                    err.contains(&format!("{command} does not support crystal input")),
                    "{err}"
                );
                assert!(err.contains(&input_formats().join(", ")), "{err}");
                assert!(!output.exists());
            }
        }
    }
}

#[test]
fn explicit_crystal_formats_are_rejected_and_molecular_overrides_are_retained() {
    for format in [
        "cif", "pdb", "ent", "vasp", "poscar", "contcar", "xyz", "extxyz",
    ] {
        let error = parsed(&["analyze", "-", "--from", format]).unwrap_err();
        assert!(error.contains("does not support crystal input"), "{error}");
    }
    for name in [
        "molecule.smi",
        "molecule.smiles",
        "molecule.txt",
        "molecule.unknown",
        "molecule",
    ] {
        assert_eq!(
            parsed(&["analyze", name]),
            Ok(Command::Analyze(Input {
                source: Source::File(name.into()),
                format: "smiles".into()
            }))
        );
    }
    for name in ["misnamed.cif", "POSCAR"] {
        assert_eq!(
            parsed(&["analyze", name, "--from", "smiles"]),
            Ok(Command::Analyze(Input {
                source: Source::File(name.into()),
                format: "smiles".into()
            }))
        );
    }
    for (name, format) in [("POSCAR.mol", "mol"), ("CONTCAR.rsk", "reshiki")] {
        assert_eq!(
            parsed(&["analyze", name]),
            Ok(Command::Analyze(Input {
                source: Source::File(name.into()),
                format: format.into()
            }))
        );
    }
}

#[test]
fn convert_command_lines_parse() {
    let file = |path: &str| Source::File(PathBuf::from(path));
    let to_file = |path: &str| Output::File(PathBuf::from(path));
    for (tokens, expected) in [
        (
            &["convert", "a.mol", "--to", "svg"][..],
            convert(file("a.mol"), "mol", "svg", Output::Stdout),
        ),
        (
            &["convert", "a.CDXML", "-o", "b.SMI"],
            convert(file("a.CDXML"), "cdxml", "smiles", to_file("b.SMI")),
        ),
        (
            &[
                "convert", "a.rsk", "--from", "auto", "-o", "-", "--to", "mol",
            ],
            convert(file("a.rsk"), "auto", "mol", Output::Stdout),
        ),
        (
            &["convert", "-", "--from", "mol", "-o", "b.png"],
            convert(Source::Stdin, "mol", "png", to_file("b.png")),
        ),
        (
            &["convert", "--smiles", "CCO", "--to", "inchi"],
            convert(
                Source::Smiles("CCO".into()),
                "smiles",
                "inchi",
                Output::Stdout,
            ),
        ),
        // A value is the next token, whatever it looks like.
        (
            &["convert", "--smiles", "-C", "--to", "mol"],
            convert(Source::Smiles("-C".into()), "smiles", "mol", Output::Stdout),
        ),
        // `--` ends the options; `-` still means standard input.
        (
            &["convert", "--to", "svg", "--", "--pages"],
            convert(file("--pages"), "smiles", "svg", Output::Stdout),
        ),
        (
            &["convert", "--from", "smiles", "--to", "svg", "--", "-"],
            convert(Source::Stdin, "smiles", "svg", Output::Stdout),
        ),
        // --to wins over the output's extension.
        (
            &["convert", "a.smi", "--to", "svg", "-o", "b.out"],
            convert(file("a.smi"), "smiles", "svg", to_file("b.out")),
        ),
    ] {
        assert_eq!(parsed(tokens), Ok(expected), "{tokens:?}");
    }
    let flags = parsed(&[
        "convert",
        "a.mol",
        "-o",
        "b.pdf",
        "--pages",
        "--force",
        "--receipt",
    ]);
    let Ok(Command::Convert(flags)) = flags else {
        panic!("{flags:?}");
    };
    assert!(flags.export.pages && flags.export.force && flags.export.receipt);
}

#[test]
fn analyze_command_lines_parse() {
    assert_eq!(
        parsed(&["analyze", "--smiles", "CCO"]),
        Ok(Command::Analyze(Input {
            source: Source::Smiles("CCO".into()),
            format: "smiles".into(),
        }))
    );
    assert_eq!(
        parsed(&["analyze", "-", "--from", "inchi"]),
        Ok(Command::Analyze(Input {
            source: Source::Stdin,
            format: "inchi".into(),
        }))
    );
}

#[test]
fn predict_nmr_command_lines_parse() {
    for nucleus in ["1H", "13C"] {
        assert_eq!(
            parsed(&["predict-nmr", "--smiles", "CCO", "--nucleus", nucleus]),
            Ok(Command::PredictNmr(PredictNmr {
                input: Input {
                    source: Source::Smiles("CCO".into()),
                    format: "smiles".into(),
                },
                nucleus,
            }))
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn predict_nmr_prints_the_mcp_value_with_smiles_atom_ids() {
    let (code, out, err) = call(&["predict-nmr", "--smiles", "CCOC(C)=O", "--nucleus", "1H"]).await;
    assert_eq!(code, SUCCESS, "{err}");
    assert!(err.is_empty(), "{err}");
    let result: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(result["experimental"], true);
    let value = &result["value"];
    assert_eq!(value["revision"], "0");
    assert_eq!(value["nucleus"], "1H");
    assert_eq!(value["credit"], crate::nmr::ATTRIBUTION);
    // The SMILES atoms 1, 2 and 5 carry H: CH3, CH2 and the acetyl CH3.
    let atoms: Vec<_> = value["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["atom"].as_str().unwrap())
        .collect();
    assert_eq!(atoms, ["1", "2", "5"]);
    let (code, out, err) = call(&["predict-nmr", "--smiles", "CCO.CC", "--nucleus", "13C"]).await;
    assert_eq!(code, FAILURE);
    assert!(out.is_empty(), "{out}");
    assert_eq!(
        err,
        "reshiki: error[failed]: NMR prediction needs exactly one molecule; this drawing has 2\n"
    );
}

#[test]
fn convert_labels_parse_with_their_nucleus() {
    let Ok(Command::Convert(convert)) = parsed(&[
        "convert",
        "--smiles",
        "CCO",
        "-o",
        "a.svg",
        "--nucleus",
        "13C",
        "--labels",
        "value",
    ]) else {
        panic!("convert with labels did not parse");
    };
    assert_eq!(
        convert.labels,
        Some(Labels {
            nucleus: "13C",
            format: "value".into(),
            decimals: 1,
        })
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn convert_writes_predicted_shifts_as_atom_numbers() {
    let svg_args = [
        "convert",
        "--smiles",
        "CCOC(C)=O",
        "--to",
        "svg",
        "--svg-text",
        "live",
        "--nucleus",
        "13C",
        "--labels",
        "both",
    ];
    let (code, out, err) = call(&svg_args).await;
    assert_eq!(code, SUCCESS, "{err}");
    assert!(err.is_empty(), "{err}");
    // 13C labels get one decimal place by default.
    for label in ["#1 · 14.2 ppm", "#4 · 170.7 ppm", "#5 · 20.9 ppm"] {
        assert!(out.contains(&format!(">{label}</text>")), "{label}");
    }
    // The journal style: the value alone.
    let value_args = svg_args.map(|arg| if arg == "both" { "value" } else { arg });
    let (code, out, err) = call(&value_args).await;
    assert_eq!(code, SUCCESS, "{err}");
    for label in ["14.2", "170.7", "20.9"] {
        assert!(out.contains(&format!(">{label}</text>")), "{label}");
    }
    assert!(!out.contains(" ppm<"), "{out}");
    let cdxml_args = [
        "convert",
        "--smiles",
        "CCOC(C)=O",
        "--to",
        "cdxml",
        "--nucleus",
        "1H",
        "--labels",
        "ppm",
    ];
    let (code, out, err) = call(&cdxml_args).await;
    assert_eq!(code, SUCCESS, "{err}");
    // 1H labels get two.
    assert!(out.contains("AtomNumber=\"1.28 ppm\""), "{out}");
    let (code, out, err) = call(&[
        "convert",
        "--smiles",
        "CCOC(C)=O",
        "--to",
        "cdxml",
        "--nucleus",
        "13C",
        "--labels",
        "ppm",
        "--decimals",
        "3",
    ])
    .await;
    assert_eq!(code, SUCCESS, "{err}");
    assert!(out.contains("AtomNumber=\"170.700 ppm\""), "{out}");
    let (code, out, err) = call(&[
        "convert",
        "--smiles",
        "CCO.CC",
        "--to",
        "svg",
        "--nucleus",
        "1H",
        "--labels",
        "numbers",
    ])
    .await;
    assert_eq!(code, FAILURE);
    assert!(out.is_empty(), "{out}");
    assert_eq!(
        err,
        "reshiki: error[failed]: NMR prediction needs exactly one molecule; this drawing has 2\n"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn analyze_json_preserves_rdkit_formula_and_adds_display_formula() {
    let (code, out, err) = call(&["analyze", "--smiles", "[13CH3][2H]"]).await;
    assert_eq!(code, SUCCESS, "{err}");
    let result: Value = serde_json::from_str(&out).unwrap();
    let analysis = &result["value"]["analysis"];
    assert_eq!(analysis["formula"], "CH4");
    assert_eq!(analysis["display_formula"], "¹³CH₃²H");
    assert!(analysis.get("mass_percent").is_none());
}

#[test]
fn name_command_lines_parse() {
    for (tokens, source, format, json) in [
        (
            &["name", "--smiles", "CCO"][..],
            Source::Smiles("CCO".into()),
            "smiles",
            false,
        ),
        (&["name", "-", "--from", "mol"], Source::Stdin, "mol", false),
        (
            &["name", "--smiles", "C", "--json"],
            Source::Smiles("C".into()),
            "smiles",
            true,
        ),
        (
            &["name", "a.MOL"],
            Source::File("a.MOL".into()),
            "mol",
            false,
        ),
        (
            &["name", "misnamed.cif", "--from", "smiles"],
            Source::File("misnamed.cif".into()),
            "smiles",
            false,
        ),
    ] {
        assert_eq!(
            parsed(tokens),
            Ok(Command::Name(Name {
                input: Input {
                    source,
                    format: format.into(),
                },
                json,
                locants: false,
                isotope_style: crate::naming::IsotopeStyle::Iupac,
            })),
            "{tokens:?}"
        );
    }
}

#[test]
fn name_locants_implies_json_output_and_rejects_duplicate_flags() {
    assert_eq!(
        parsed(&["name", "--smiles", "OCC", "--locants"]),
        Ok(Command::Name(Name {
            input: Input {
                source: Source::Smiles("OCC".into()),
                format: "smiles".into(),
            },
            json: false,
            locants: true,
            isotope_style: crate::naming::IsotopeStyle::Iupac,
        }))
    );
    assert_eq!(
        parsed(&["name", "--smiles", "C", "--locants", "--locants"]),
        Err("--locants given more than once".into())
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn name_locants_reports_parent_atoms_in_imported_atom_order() {
    for flags in [vec!["--locants"], vec!["--json", "--locants"]] {
        let mut tokens = vec!["name", "--smiles", "OCC"];
        tokens.extend(flags);
        let (code, out, err) = call(&tokens).await;
        assert_eq!(code, SUCCESS, "{err}");
        assert!(err.is_empty(), "{err}");
        let result: Value = serde_json::from_str(&out).unwrap();
        assert_eq!(result["value"]["name"], "ethanol");
        assert_eq!(result["value"]["locants"], json!([null, "1", "2"]));
        // The JSON line is wrapped like the other commands' results.
        assert_eq!(result["warnings"], json!([]));
        assert_eq!(result["versions"]["app"], crate::updates::CURRENT_VERSION);
        assert_eq!(result["versions"]["document"], crate::document::VERSION);
        assert_eq!(result["experimental"], true);
    }
}

#[test]
fn isotope_style_command_line_is_explicit_and_checked() {
    for (value, expected) in [
        ("iupac", crate::naming::IsotopeStyle::Iupac),
        ("boughton", crate::naming::IsotopeStyle::Boughton),
    ] {
        let Ok(Command::Name(name)) =
            parsed(&["name", "--smiles", "[2H]C", "--isotope-style", value])
        else {
            panic!("{value}")
        };
        assert_eq!(name.isotope_style, expected);
    }
    assert_eq!(
        parsed(&["name", "--smiles", "C", "--isotope-style", "cas"]),
        Err("--isotope-style must be iupac or boughton".into())
    );
    assert!(parsed(&["name", "--smiles", "C", "--isotope-style"]).is_err());
    assert!(
        parsed(&[
            "name",
            "--smiles",
            "C",
            "--isotope-style",
            "iupac",
            "--isotope-style",
            "boughton"
        ])
        .is_err()
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn name_prints_one_plain_name_without_a_banner() {
    let (code, out, err) = call(&["name", "--smiles", "CC(=O)O"]).await;
    assert_eq!(code, SUCCESS, "{err}");
    assert_eq!(out, "acetic acid\n");
    assert!(err.is_empty(), "{err}");
}

#[tokio::test(flavor = "multi_thread")]
async fn name_preserves_unspecified_smiles_double_bonds() {
    for (smiles, expected) in [
        ("CC=CC", "but-2-ene"),
        ("CCC=CC", "pent-2-ene"),
        ("C/C=C/C=CC", "(4E)-hexa-2,4-diene"),
        ("FC=CCl", "1-chloro-2-fluoroethene"),
        ("C1=CCCCCCC1", "cyclooctene"),
        ("C/C=C/C", "(2E)-but-2-ene"),
        (r"C/C=C\C", "(2Z)-but-2-ene"),
        ("C1=CCCCC1", "cyclohexene"),
        ("C1=CCCCCC1", "cycloheptene"),
        ("CC=C=C=CC", "hexa-2,3,4-triene"),
        ("C/C=C=C=CC", "hexa-2,3,4-triene"),
        ("CC=C=C=C/C", "hexa-2,3,4-triene"),
        ("CC=C=CC", "penta-2,3-diene"),
        ("C/C=C=C/C", "penta-2,3-diene"),
        ("C/C=C=C=C=C/C", "hepta-2,3,4,5-tetraene"),
        ("C/C=C/C=C/C", "(2E,4E)-hexa-2,4-diene"),
        // Cumulenes with identical ligands at one end have no E/Z.
        ("C/C(C)=C=C=C/C", "2-methylhexa-2,3,4-triene"),
        ("C/C(C)=C=C=C(/C)C", "2,5-dimethylhexa-2,3,4-triene"),
        ("[CH3:1]/C([CH3:2])=C=C=C/C", "2-methylhexa-2,3,4-triene"),
        ("[2H]/C([2H])=C=C=C/C", "(1,1-2H2)penta-1,2,3-triene"),
        (
            "C/C=C/C(/C=C/C)=C=C=C/C=C/C",
            "(2E,8E)-4-[(1E)-prop-1-en-1-yl]deca-2,4,5,6,8-pentaene",
        ),
    ] {
        let (code, out, err) = call(&["name", "--smiles", smiles, "--json"]).await;
        assert_eq!(code, SUCCESS, "{smiles}: {err}");
        assert!(err.is_empty(), "{smiles}: {err}");
        let result: Value = serde_json::from_str(&out).unwrap();
        assert_eq!(result["value"]["name"], expected, "{smiles}: {out}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn name_accepts_exact_charge_separated_inorganic_graphs() {
    for (smiles, expected, retained) in [
        ("[O-][O+]=O", "ozone", true),
        ("O=[O+][O-]", "ozone", true),
        ("[N-]=[N+]=N", "hydrazoic acid", true),
        ("[N-]=[N+]=[N-]", "azide", false),
        ("C[N+](=O)[O-]", "nitromethane", false),
    ] {
        let (code, out, err) = call(&["name", "--smiles", smiles]).await;
        assert_eq!(code, SUCCESS, "{smiles}: {err}");
        assert_eq!(out.trim(), expected);
        let (code, out, err) = call(&["name", "--smiles", smiles, "--json"]).await;
        assert_eq!(code, SUCCESS, "{smiles}: {err}");
        let result: Value = serde_json::from_str(&out).unwrap();
        assert_eq!(result["value"]["name"], expected);
        assert_eq!(result["value"]["reason"] == "retained_name", retained);
        if retained {
            assert_eq!(result["value"]["aliases"], json!([]));
            assert_eq!(result["value"]["preferred"], false);
            assert_eq!(
                result["value"]["detail"],
                crate::naming::RETAINED_NAME_DETAIL
            );
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn name_machine_output_reports_execution_errors() {
    for (smiles, flag, detail) in [
        ("[O]", "--json", "This structure can't be named locally yet"),
        (
            "CC=[C@AL1]=CC",
            "--locants",
            "allene or coordination stereo",
        ),
    ] {
        let (code, out, err) = call(&["name", "--smiles", smiles, flag]).await;
        assert_eq!(code, FAILURE);
        assert!(err.contains(detail), "{err}");
        let result: Value = serde_json::from_str(&out).expect("one JSON error on stdout");
        assert_eq!(result["error"]["code"], "failed");
        assert!(
            result["error"]["message"]
                .as_str()
                .unwrap()
                .contains(detail)
        );
        assert!(result.get("value").is_none());
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn name_rejects_specified_cumulene_ez_without_printing_a_name() {
    for smiles in [
        "C/C=C=C=C/C",
        r"C/C=C=C=C\C",
        "C/C=C=C=C=C=C/C",
        r"C/C=C=C=C=C=C\C",
        "[2H]/C=C=C=C/C",
        r"[2H]/C=C=C=C\C",
        "[3H]/C=C=C=C/C",
        "[2H]/C=C=C=C=C=C/C",
        "[2H]/C([H])=C=C=C/C",
        "F/C=C=C=C/Cl",
        "C/C(Cl)=C=C=C(/C)F",
        "C(=C=C=C/C)/C",
        r"C/C=C/C(=C=C=C/F)/C=C\C",
        r"C/C=C/C(=C=C=C\F)/C=C\C",
        "[H]/N=C=C=C/C",
        r"[H]/N=C=C=C\C",
        "C/N=C=C=C/C",
        "C/C=C=C=C/C.CC",
        "C/1=C=C=C/CCCC1",
        "C/C=C=C=c1/cccc[nH]1",
        "C/C=C=C=c1cccc[nH]/1",
    ] {
        for json in [false, true] {
            let mut tokens = vec!["name", "--smiles", smiles];
            if json {
                tokens.push("--json");
            }
            let (code, out, err) = call(&tokens).await;
            assert_eq!(code, FAILURE, "{smiles}: {err}");
            if json {
                let result: Value = serde_json::from_str(&out).unwrap();
                assert_eq!(result["error"]["code"], "failed");
                assert!(result.get("value").is_none());
            } else {
                assert!(out.is_empty(), "{smiles}: {out}");
            }
            assert!(
                err.contains("Naming does not support cumulene E/Z configuration yet; no less specific name was substituted"),
                "{smiles}: {err}"
            );
        }
    }
    let (code, out, err) = call(&["name", "--smiles", "CC=[C@AL1]=CC", "--json"]).await;
    assert_eq!(code, FAILURE, "{err}");
    let result: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(result["error"]["code"], "failed");
    assert!(result.get("value").is_none());
    assert!(
        err.contains("Naming does not support allene or coordination stereo classes"),
        "{err}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn name_checks_raw_smiles_files_including_auto_format() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("cumulene.smi");
    std::fs::write(&path, "C/C=C=C=C/C cumulene\n").unwrap();
    for format in [None, Some("smiles"), Some("auto")] {
        let mut tokens = vec!["name", path.to_str().unwrap(), "--json"];
        if let Some(format) = format {
            tokens.extend(["--from", format]);
        }
        let (code, out, err) = call(&tokens).await;
        assert_eq!(code, FAILURE, "{format:?}: {err}");
        let result: Value = serde_json::from_str(&out).unwrap();
        assert_eq!(result["error"]["code"], "failed");
        assert!(result.get("value").is_none());
        assert!(
            err.contains("Naming does not support cumulene E/Z configuration yet"),
            "{format:?}: {err}"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn name_json_reports_preferred_and_nonpreferred_rule_paths() {
    use crate::naming::{NameReason, NameStatus};

    for (smiles, expected, status, reason, aliases, alternatives) in [
        (
            "CCO",
            "ethanol",
            NameStatus::Preferred,
            Value::Null,
            json!(["ethanol", "ethyl alcohol"]),
            json!([]),
        ),
        (
            "CC(=O)[O-].[Na+]",
            "sodium acetate",
            NameStatus::Preferred,
            Value::Null,
            json!([]),
            json!([]),
        ),
        (
            "[13CH3]CO",
            "(2-13C)ethan-1-ol",
            NameStatus::Unverified(NameReason::IsotopePlacement),
            json!("isotope_placement"),
            json!([]),
            json!([]),
        ),
        (
            "O=[PH]1C=CC1",
            "1lambda^5-phosphet-1(2H)-one",
            NameStatus::Unverified(NameReason::LambdaParentHydrogen),
            json!("lambda_parent_hydrogen"),
            json!([]),
            json!([]),
        ),
        (
            "CC(=NN)C",
            "propan-2-one hydrazone",
            NameStatus::NotPreferred(NameReason::FunctionalClass),
            json!("functional_class"),
            json!([]),
            json!([]),
        ),
        (
            "C1Cc2ccc(cc2)CCc2ccc1cc2",
            "tricyclo[8.2.2.2^{4,7}]hexadeca-1(12),4,6,10,13,15-hexaene",
            NameStatus::NotPreferred(NameReason::Phane),
            json!("phane"),
            json!([]),
            json!([{"name": "1,4(1,4)-dibenzenacyclohexaphane", "status": "unverified", "reason": "phane"}]),
        ),
        (
            "C1Cc2cccc(c2)CCc2cccc1c2",
            "tricyclo[9.3.1.1^{4,8}]hexadeca-1(15),4(16),5,7,11,13-hexaene",
            NameStatus::NotPreferred(NameReason::Phane),
            json!("phane"),
            json!([]),
            json!([{"name": "1,4(1,3)-dibenzenacyclohexaphane", "status": "unverified", "reason": "phane"}]),
        ),
    ] {
        let (code, out, err) = call(&["name", "--smiles", smiles, "--json"]).await;
        assert_eq!(code, SUCCESS, "{smiles}: {err}");
        assert!(err.is_empty(), "{smiles}: {err}");
        let line = out.strip_suffix('\n').unwrap();
        let result: Value = serde_json::from_str(line).unwrap();
        assert_eq!(line, result.to_string(), "one minified JSON line");
        let value = &result["value"];
        assert_eq!(value["name"], expected, "{smiles}");
        assert_eq!(
            value["preferred"],
            status == NameStatus::Preferred,
            "{smiles}"
        );
        assert_eq!(
            value["status"],
            serde_json::to_value(status).unwrap()["status"],
            "{smiles}"
        );
        assert_eq!(value["reason"], reason, "{smiles}");
        assert_eq!(value["detail"], status.detail(), "{smiles}");
        assert_eq!(value["aliases"], aliases, "{smiles}");
        assert_eq!(value["alternatives"], alternatives, "{smiles}");
        assert_eq!(result["experimental"], true);
        assert_eq!(result["api"]["stability"], "experimental");
        assert_eq!(
            result["api"]["operation_api"],
            crate::envelope::OPERATION_API_VERSION
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn name_json_keeps_biochemical_aliases_stereospecific() {
    for (smiles, aliases) in [
        ("N[C@@H](C)C(=O)O", json!(["L-alanine"])),
        ("N[C@H](C)C(=O)O", json!([])),
        ("NC(C)C(=O)O", json!([])),
    ] {
        let (code, out, err) = call(&["name", "--smiles", smiles, "--json"]).await;
        assert_eq!(code, SUCCESS, "{smiles}: {err}");
        let result: Value = serde_json::from_str(&out).unwrap();
        assert_eq!(result["value"]["aliases"], aliases, "{smiles}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn name_declined_inputs_fail_without_a_name() {
    // Import would drop the allene stereo; the raw SMILES check declines it.
    for smiles in ["CC.O", "[13CH3][NH]", "FC=[C@AL1]=CF"] {
        for json in [false, true] {
            let mut tokens = vec!["name", "--smiles", smiles];
            if json {
                tokens.push("--json");
            }
            let (code, out, err) = call(&tokens).await;
            assert_eq!(code, FAILURE, "{tokens:?}: {err}");
            if json {
                let result: Value = serde_json::from_str(&out).unwrap();
                assert_eq!(result["error"]["code"], "failed");
                assert!(result.get("value").is_none());
            } else {
                assert!(out.is_empty(), "{tokens:?}: {out}");
            }
            assert!(err.starts_with("reshiki: error: "), "{tokens:?}: {err}");
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn name_boughton_option_controls_the_generated_name_and_status() {
    let (code, out, err) = call(&[
        "name",
        "--smiles",
        "[2H]C([2H])([2H])O[2H]",
        "--isotope-style",
        "boughton",
        "--json",
    ])
    .await;
    assert_eq!(code, SUCCESS, "{err}");
    let result: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(result["value"]["name"], "methanol-d4");
    assert_eq!(result["value"]["status"], "not_preferred");
    assert_eq!(result["value"]["reason"], "boughton_isotope");
}

#[test]
fn render_command_lines_parse() {
    let render = |source: Source, from: &str, to: &str, output: Output| Render {
        editable: true,
        input: Input {
            source,
            format: from.into(),
        },
        preview: Preview {
            format: to.into(),
            svg_text: SvgText::Outline,
            output,
            width: None,
            height: None,
            force: false,
        },
    };
    let mut sized = render(Source::Stdin, "mol", "png", Output::Stdout);
    sized.preview.width = Some(640);
    sized.preview.height = Some(480);
    sized.preview.force = true;
    // The render tool checks the size's range.
    let mut zero = render(Source::File("a.mol".into()), "mol", "svg", Output::Stdout);
    zero.preview.width = Some(0);
    for (tokens, expected) in [
        (
            &["render", "a.rsk", "-o", "b.PNG"][..],
            render(
                Source::File("a.rsk".into()),
                "reshiki",
                "png",
                Output::File("b.PNG".into()),
            ),
        ),
        (
            &["render", "--smiles", "CCO", "--to", "svg"],
            render(
                Source::Smiles("CCO".into()),
                "smiles",
                "svg",
                Output::Stdout,
            ),
        ),
        (
            &[
                "render", "-", "--from", "mol", "--to", "png", "-o", "-", "--width", "640",
                "--height", "+480", "--force",
            ],
            sized,
        ),
        (&["render", "a.mol", "--to", "svg", "--width", "0"], zero),
    ] {
        assert_eq!(parsed(tokens), Ok(Command::Render(expected)), "{tokens:?}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn svg_text_defaults_to_outlines_and_live_keeps_labels() {
    let directory = tempfile::tempdir().unwrap();
    let proposal = directory.path().join("proposal.json");
    std::fs::write(&proposal, include_str!("skill/esterification.json")).unwrap();
    for command in ["convert", "render", "compose"] {
        let input = if command == "compose" {
            vec![proposal.clone().into_os_string()]
        } else {
            vec!["--smiles".into(), "CCO".into()]
        };
        for live in [false, true] {
            let mut tokens = vec![command.into()];
            tokens.extend(input.clone());
            tokens.extend(["--to".into(), "svg".into()]);
            if live {
                tokens.extend(["--svg-text".into(), "live".into()]);
            }
            let (code, svg, err) = call_os(tokens).await;
            assert_eq!(code, SUCCESS, "{command}, live={live}: {err}");
            assert_eq!(svg.contains("<text"), live, "{command}: {svg}");
            if !live {
                assert!(svg.contains("<path"), "{command}: {svg}");
            }
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn outlined_svg_receipt_counts_the_written_bytes() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("drawing.svg");
    let (code, out, err) = call_os(vec![
        "convert".into(),
        "--smiles".into(),
        "CCO".into(),
        "-o".into(),
        path.clone().into_os_string(),
        "--receipt".into(),
    ])
    .await;
    assert_eq!(code, SUCCESS, "{err}");
    let bytes = std::fs::read(path).unwrap();
    let receipt: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(receipt["receipt"]["byte_len"], json!(bytes.len()));
    assert!(!String::from_utf8(bytes).unwrap().contains("<text"));
}

#[tokio::test(flavor = "multi_thread")]
async fn invalid_svg_text_is_a_usage_error_for_every_svg_command() {
    for command in ["convert", "render", "compose"] {
        let (code, out, err) = call(&[
            command,
            "missing.file",
            "--to",
            "svg",
            "--svg-text",
            "invalid",
        ])
        .await;
        assert_eq!(code, USAGE, "{command}");
        assert!(out.is_empty(), "{command}: {out}");
        assert_eq!(err, "reshiki: --svg-text must be live or outline\n");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn steroid_alpha_beta_survives_cleanup_exchange_and_cli_render() {
    use crate::{
        chemistry::{self, document as molecular},
        document::Document,
    };

    for bytes in [
        include_bytes!("../../crates/model/fonts/LiberationSans-Regular.ttf").as_slice(),
        include_bytes!("../../crates/model/fonts/LiberationSans-Italic.ttf").as_slice(),
    ] {
        crate::style::add_font(bytes.to_vec()).unwrap();
    }
    let parsed = nazuchem_n2s::Parser::new().unwrap().parse(
        "estra-1,3,5(10)-triene-3,17beta-diol",
        &nazuchem_n2s::ParseOptions::default(),
    );
    let smiles = parsed.structure.unwrap().semantic_cxsmiles().unwrap();
    let input = chemistry::smiles::read(&smiles).unwrap();
    let state = input.prepared.state;
    let positions = chemistry::depict::compute(
        &state,
        &vec![None; state.graph.atoms.len()],
        None,
        Default::default(),
    )
    .unwrap()
    .positions;
    let molecule = molecular::Molecule {
        rdkit_version: chemistry::RDKIT_VERSION,
        ids: (1..=positions.len() as u64).collect(),
        state,
        positions,
    };
    let drawing = molecular::for_import(&molecule, false, &input.prepared.dummy_labels).unwrap();
    let labels = drawing.labels().unwrap();
    let mut doc = drawing.finish(labels).unwrap();
    doc.atom_labels.stereo = true;
    doc.atom_labels.steroid_alpha_beta = true;
    doc.atom_labels.roman_stereo_parentheses = true;
    doc.drawing_style.font_family = "Liberation Sans".into();
    for atom in &mut doc.atoms {
        atom.display.stereo.style.family = "Liberation Sans".into();
    }
    let mut request = crate::engine::Request::molecule("clean", doc);
    request.cleanup = Some(crate::cleanup::Options {
        iupac_orientation: true,
        ..Default::default()
    });
    let engine = crate::engine::LocalEngine::in_process();
    doc = engine.request(request).await.unwrap().document.unwrap();
    assert!(
        doc.atoms
            .iter()
            .any(|atom| atom.steroid_label.as_deref() == Some("17β"))
    );
    for format in ["cdxml", "cdx"] {
        use base64::{Engine, engine::general_purpose::STANDARD};
        let mut request = crate::engine::Request::molecule("export", doc.clone());
        request.format = Some(format.into());
        let output = engine.request(request).await.unwrap().output.unwrap();
        let xml = if format == "cdx" {
            crate::exchange::from_cdx(&STANDARD.decode(output).unwrap()).unwrap()
        } else {
            output
        };
        assert!(xml.contains("17β"), "{xml}");
        assert!(!xml.contains("(17β)"));
    }
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("estradiol.rsk");
    std::fs::write(&path, serde_json::to_vec(&doc).unwrap()).unwrap();
    assert!(
        Document::from_native_file(&std::fs::read(&path).unwrap())
            .unwrap()
            .atoms
            .iter()
            .all(|atom| atom.steroid_label.is_none())
    );
    let (code, svg, err) = call_os(vec![
        "render".into(),
        path.into_os_string(),
        "--to".into(),
        "svg".into(),
        "--svg-text".into(),
        "live".into(),
    ])
    .await;
    assert_eq!(code, SUCCESS, "{err}");
    assert!(svg.contains("17β"), "{svg}");
    assert!(!svg.contains("(17β)"));
}

#[tokio::test(flavor = "multi_thread")]
async fn undefined_xi_survives_native_reload_and_figure_exports() {
    use crate::document::{Document, Point};

    for bytes in [
        include_bytes!("../../crates/model/fonts/LiberationSans-Regular.ttf").as_slice(),
        include_bytes!("../../crates/model/fonts/LiberationSans-Italic.ttf").as_slice(),
    ] {
        crate::style::add_font(bytes.to_vec()).unwrap();
    }
    let mut doc = Document::default();
    let center = doc.add_atom("C", Point::default());
    for (element, position) in [
        ("F", Point::new(28., 0.)),
        ("Cl", Point::new(-14., -24.)),
        ("Br", Point::new(-14., 24.)),
    ] {
        let id = doc.add_atom(element, position);
        doc.add_bond(center, id, 1, "plain");
    }
    doc.atom_labels.stereo = true;
    doc.atom_labels.mark_undefined_stereocentres = true;
    doc.drawing_style.font_family = "Liberation Sans".into();
    doc.atom_mut(center).unwrap().display.stereo.style.family = "Liberation Sans".into();
    let engine = crate::engine::LocalEngine::in_process();
    let checked = crate::export::checked_document(&engine, doc.clone())
        .await
        .unwrap();
    let question_pdf = crate::export::drawing(&checked, "pdf").unwrap();
    doc.atom_labels.undefined_xi = true;
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("undefined.rsk");
    for roman in [false, true] {
        doc.atom_labels.roman_stereo_parentheses = roman;
        std::fs::write(&path, serde_json::to_vec(&doc).unwrap()).unwrap();
        let (code, svg, err) = call_os(vec![
            "render".into(),
            path.clone().into_os_string(),
            "--to".into(),
            "svg".into(),
            "--svg-text".into(),
            "live".into(),
        ])
        .await;
        assert_eq!(code, SUCCESS, "{err}");
        let xml = roxmltree::Document::parse(&svg).unwrap();
        let labels: String = xml
            .descendants()
            .filter(|node| node.is_text())
            .filter_map(|node| node.text())
            .collect();
        assert!(labels.contains('Ξ'), "{svg}");
        assert!(!labels.contains('?'), "{svg}");
        let opened = Document::from_native_file(&std::fs::read(&path).unwrap()).unwrap();
        let checked = crate::export::checked_document(&engine, opened)
            .await
            .unwrap();
        let pdf = crate::export::drawing(&checked, "pdf").unwrap();
        assert!(pdf.starts_with(b"%PDF-"));
        assert_ne!(pdf, question_pdf);
    }
}

#[test]
fn compose_command_lines_parse() {
    assert_eq!(
        parsed(&["compose", "p.json", "-o", "s.svg"]),
        Ok(Command::Compose(Compose {
            editable: true,
            proposal: Some("p.json".into()),
            export: export("svg", Output::File("s.svg".into())),
        }))
    );
    assert_eq!(
        parsed(&[
            "compose",
            "-",
            "-o",
            "s.pdf",
            "--pages",
            "--force",
            "--receipt"
        ]),
        Ok(Command::Compose(Compose {
            editable: true,
            proposal: None,
            export: Export {
                pages: true,
                force: true,
                receipt: true,
                ..export("pdf", Output::File("s.pdf".into()))
            },
        }))
    );
    assert_eq!(
        parsed(&["compose", "p.json", "--to", "svg", "--no-editable-drawing"]),
        Ok(Command::Compose(Compose {
            editable: false,
            proposal: Some("p.json".into()),
            export: export("svg", Output::Stdout),
        }))
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn usage_errors_exit_2_before_any_work() {
    let unsupported = |format: &str| {
        format!(
            "unsupported output format `{format}`; supported: {}",
            output_formats().join(", ")
        )
    };
    let unsupported_render =
        |format: &str| format!("unsupported output format `{format}`; supported: png, svg");
    let unknown_from = format!(
        "unknown input format `unknown`; supported: {}",
        IMPORT_FORMATS.join(", ")
    );
    let cases: Vec<(&[&str], String)> = vec![
        (&["tools", "x"], "tools takes no arguments".into()),
        (&["tools", "--json"], "tools takes no arguments".into()),
        (&["tools", "tools"], "tools takes no arguments".into()),
        (
            &["schema"],
            "schema needs a name: proposal or mechanism".into(),
        ),
        (
            &["schema", "x"],
            "unknown schema `x`; supported: proposal, mechanism".into(),
        ),
        (
            &["schema", "proposal", "x"],
            "schema takes one input; unexpected `x`".into(),
        ),
        (
            &["schema", "proposal", "proposal"],
            "schema takes one input; unexpected `proposal`".into(),
        ),
        (
            &["schema", "--to", "svg"],
            "schema does not take --to".into(),
        ),
        (&["schema", "--x"], "unknown option `--x`".into()),
        (
            &["help", "--json", "--json"],
            "--json given more than once".into(),
        ),
        (
            &["help", "--json", "a", "b"],
            "help takes at most one command".into(),
        ),
        (
            &["help", "--json", "x"],
            format!("unknown command `x`; run `{PROGRAM} --cli help`"),
        ),
        (
            &["help", "--to"],
            format!("unknown command `--to`; run `{PROGRAM} --cli help`"),
        ),
        (
            &["help", "--", "convert"],
            "help takes at most one command".into(),
        ),
        // --json stays unknown to file commands other than name.
        (&["convert", "--json"], "unknown option `--json`".into()),
        (&["analyze", "--json"], "unknown option `--json`".into()),
        (&["render", "--json"], "unknown option `--json`".into()),
        (&["compose", "--json"], "unknown option `--json`".into()),
        (
            &["convert"],
            "convert needs an input: a file, - for standard input, or --smiles TEXT".into(),
        ),
        (
            &["convert", "a.mol", "b.mol", "--to", "svg"],
            "convert takes one input; unexpected `b.mol`".into(),
        ),
        (
            &["convert", "a.mol", "--smiles", "C", "--to", "svg"],
            "convert takes one input: INPUT, - or --smiles, not both".into(),
        ),
        (
            &["convert", "-", "--smiles", "C", "--to", "svg"],
            "convert takes one input: INPUT, - or --smiles, not both".into(),
        ),
        (
            &["convert", "-", "--to", "svg"],
            "reading standard input (-) needs --from FORMAT".into(),
        ),
        (
            &[
                "convert", "--smiles", "C", "--from", "smiles", "--to", "svg",
            ],
            "--smiles cannot be combined with --from".into(),
        ),
        (
            &["convert", "a.mol", "--from", "unknown", "--to", "svg"],
            unknown_from,
        ),
        (
            &["convert", "a.mol", "--to", "svg", "--to", "png"],
            "--to given more than once".into(),
        ),
        (
            &["convert", "a.mol", "--force", "--to", "svg", "--force"],
            "--force given more than once".into(),
        ),
        (
            &["convert", "a.mol", "--bogus"],
            "unknown option `--bogus`".into(),
        ),
        (&["convert", "a.mol", "--to"], "--to needs a value".into()),
        (
            &["convert", "a.mol"],
            "writing to standard output needs --to FORMAT".into(),
        ),
        (
            &["convert", "a.mol", "-o", "-"],
            "writing to standard output needs --to FORMAT".into(),
        ),
        (
            &["convert", "a.mol", "-o", "b"],
            "cannot tell the output format of `b`; pass --to FORMAT".into(),
        ),
        (
            &["convert", "a.mol", "-o", ""],
            "-o needs a file name".into(),
        ),
        (&["convert", "a.mol", "--to", "xyz"], unsupported("xyz")),
        (&["convert", "a.mol", "-o", "b.zip"], unsupported("zip")),
        (&["convert", "a.mol", "-o", "b.emf"], unsupported("emf")),
        (&["convert", "a.mol", "--to", "name"], unsupported("name")),
        (
            &["convert", "a.mol", "--to", "svg", "--pages"],
            "--pages is valid only with pdf output".into(),
        ),
        (
            &["convert", "a.mol", "--to", "png", "--pages"],
            "--pages is valid only with pdf output".into(),
        ),
        (
            &["convert", "a.mol", "--to", "svg", "--receipt"],
            "--receipt needs -o FILE".into(),
        ),
        (
            &["convert", "a.mol", "--to", "svg", "-o", "-", "--receipt"],
            "--receipt needs -o FILE".into(),
        ),
        (
            &["name"],
            "name needs an input: a file, - for standard input, or --smiles TEXT".into(),
        ),
        (
            &["name", "--smiles", "C", "--to", "mol"],
            "name does not take --to".into(),
        ),
        (
            &["name", "--smiles", "C", "-o", "x.mol"],
            "name does not take -o".into(),
        ),
        (
            &["name", "--smiles", "C", "--json", "--json"],
            "--json given more than once".into(),
        ),
        (
            &["analyze"],
            "analyze needs an input: a file, - for standard input, or --smiles TEXT".into(),
        ),
        (
            &["analyze", "--smiles", "C", "--to", "mol"],
            "analyze does not take --to".into(),
        ),
        (
            &["analyze", "--smiles", "C", "-o", "x.mol"],
            "analyze does not take -o".into(),
        ),
        (
            &["analyze", "--smiles", "C", "--pages"],
            "analyze does not take --pages".into(),
        ),
        (
            &["analyze", "--smiles", "C", "--force"],
            "analyze does not take --force".into(),
        ),
        (
            &["analyze", "--smiles", "C", "--receipt"],
            "analyze does not take --receipt".into(),
        ),
        (
            &["analyze", "-"],
            "reading standard input (-) needs --from FORMAT".into(),
        ),
        (
            &["analyze", "--smiles", "C", "--width", "5"],
            "analyze does not take --width".into(),
        ),
        (
            &["analyze", "--smiles", "C", "--nucleus", "1H"],
            "analyze does not take --nucleus".into(),
        ),
        (
            &["render", "--smiles", "C", "--to", "svg", "--nucleus", "1H"],
            "render does not take --nucleus".into(),
        ),
        (
            &["render", "--smiles", "C", "--to", "svg", "--labels", "both"],
            "render does not take --labels".into(),
        ),
        (
            &[
                "convert", "--smiles", "C", "--to", "svg", "--labels", "both",
            ],
            "--labels needs --nucleus 1H or 13C".into(),
        ),
        (
            &["convert", "--smiles", "C", "--to", "svg", "--decimals", "2"],
            "--decimals needs --labels value, numbers, ppm or both".into(),
        ),
        (
            &[
                "convert",
                "--smiles",
                "C",
                "--to",
                "svg",
                "--nucleus",
                "1H",
                "--labels",
                "ppm",
                "--decimals",
                "5",
            ],
            "--decimals must be a whole number from 0 to 4".into(),
        ),
        (
            &[
                "convert",
                "--smiles",
                "C",
                "--to",
                "svg",
                "--nucleus",
                "1H",
                "--labels",
                "ppm",
                "--decimals",
                "-1",
            ],
            "--decimals must be a whole number from 0 to 4".into(),
        ),
        (
            &["convert", "--smiles", "C", "--to", "svg", "--nucleus", "1H"],
            "--nucleus needs --labels value, numbers, ppm or both".into(),
        ),
        (
            &[
                "convert",
                "--smiles",
                "C",
                "--to",
                "svg",
                "--nucleus",
                "1H",
                "--labels",
                "atom",
            ],
            "--labels must be value, numbers, ppm or both".into(),
        ),
        (
            &[
                "convert",
                "--smiles",
                "C",
                "--to",
                "svg",
                "--nucleus",
                "H1",
                "--labels",
                "ppm",
            ],
            "--nucleus must be 1H or 13C".into(),
        ),
        (
            &[
                "convert",
                "--smiles",
                "C",
                "--to",
                "mol",
                "--nucleus",
                "1H",
                "--labels",
                "ppm",
            ],
            "--labels needs an output that keeps atom numbers: svg, png, pdf, cdxml, cdx".into(),
        ),
        (
            &["predict-nmr", "--smiles", "C"],
            "predict-nmr needs --nucleus 1H or 13C".into(),
        ),
        (
            &["predict-nmr", "--smiles", "C", "--nucleus", "H1"],
            "--nucleus must be 1H or 13C".into(),
        ),
        (
            &["predict-nmr", "--nucleus", "1H"],
            "predict-nmr needs an input: a file, - for standard input, or --smiles TEXT".into(),
        ),
        (
            &[
                "predict-nmr",
                "--smiles",
                "C",
                "--nucleus",
                "1H",
                "--to",
                "svg",
            ],
            "predict-nmr does not take --to".into(),
        ),
        (
            &["convert", "a.mol", "--to", "png", "--height", "5"],
            "convert does not take --height".into(),
        ),
        (
            &["render"],
            "render needs an input: a file, - for standard input, or --smiles TEXT".into(),
        ),
        (
            &["render", "a.mol", "-o", "x.pdf"],
            unsupported_render("pdf"),
        ),
        (
            &["render", "a.mol", "--to", "mol"],
            unsupported_render("mol"),
        ),
        (
            &["render", "a.mol", "-o", "x.smi"],
            unsupported_render("smiles"),
        ),
        (
            &["render", "a.mol"],
            "writing to standard output needs --to FORMAT".into(),
        ),
        (
            &["render", "a.mol", "--to", "png", "--width", "wide"],
            "--width must be a whole number of pixels, not `wide`".into(),
        ),
        (
            &["render", "a.mol", "--to", "png", "--height", "-1"],
            "--height must be a whole number of pixels, not `-1`".into(),
        ),
        (
            &["render", "a.mol", "--to", "png", "--width", "4294967296"],
            "--width must be a whole number of pixels, not `4294967296`".into(),
        ),
        (
            &["render", "a.mol", "--to", "png", "--width"],
            "--width needs a value".into(),
        ),
        (
            &["render", "a.mol", "--to", "png", "--pages"],
            "render does not take --pages".into(),
        ),
        (
            &["render", "a.mol", "-o", "x.png", "--receipt"],
            "render does not take --receipt".into(),
        ),
        (
            &["compose"],
            "compose needs a proposal: a JSON file, or - for standard input".into(),
        ),
        (
            &["compose", "a.json", "b.json", "--to", "svg"],
            "compose takes one input; unexpected `b.json`".into(),
        ),
        (
            &["compose", "--smiles", "C", "--to", "svg"],
            "compose does not take --smiles".into(),
        ),
        (
            &["compose", "-", "--from", "mol", "--to", "svg"],
            "compose does not take --from".into(),
        ),
        (
            &["compose", "p.json", "--to", "png", "--width", "5"],
            "compose does not take --width".into(),
        ),
        (
            &["compose", "p.json"],
            "writing to standard output needs --to FORMAT".into(),
        ),
        (&["compose", "p.json", "-o", "s.zip"], unsupported("zip")),
        (
            &["compose", "p.json", "--pages", "--to", "svg"],
            "--pages is valid only with pdf output".into(),
        ),
        (
            &["compose", "p.json", "--to", "svg", "--receipt"],
            "--receipt needs -o FILE".into(),
        ),
    ];
    for (tokens, message) in cases {
        let (code, out, err) = call(tokens).await;
        assert_eq!(code, USAGE, "{tokens:?}: {err}");
        assert!(out.is_empty(), "{tokens:?}: {out}");
        assert_eq!(err, format!("reshiki: {message}\n"), "{tokens:?}");
    }
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn paths_need_not_be_utf8() {
    use std::os::unix::ffi::OsStrExt;
    let name = std::ffi::OsStr::from_bytes(b"/nonexistent/\xffdrawing.mol");
    let rest = [name.to_owned(), "-o".into(), name.to_owned()];
    let Ok(Command::Convert(convert)) = parse("convert".as_ref(), &rest) else {
        panic!("non-UTF-8 paths parse");
    };
    assert_eq!(convert.input.source, Source::File(PathBuf::from(name)));
    assert_eq!(convert.input.format, "mol");
    assert_eq!(convert.export.output, Output::File(PathBuf::from(name)));
    assert_eq!(convert.export.format, "mol");
    // Reading it fails as an input error, not a usage error.
    let args = vec![
        "convert".into(),
        name.to_owned(),
        "--to".into(),
        "svg".into(),
    ];
    let (code, out, err) = call_os(args).await;
    assert_eq!(code, FAILURE, "{err}");
    assert!(out.is_empty());
    assert!(
        err.starts_with("reshiki: error: cannot read /nonexistent/"),
        "{err}"
    );
    // Non-UTF-8 option values are reported lossily.
    let rest = ["a.mol".into(), "--to".into(), name.to_owned()];
    let message = parse("convert".as_ref(), &rest).unwrap_err();
    assert!(message.starts_with("unsupported output format `/nonexistent/\u{fffd}drawing.mol`"));
    let rest = [
        "--smiles".into(),
        name.to_owned(),
        "--to".into(),
        "svg".into(),
    ];
    let message = parse("convert".as_ref(), &rest).unwrap_err();
    assert_eq!(message, "--smiles text must be UTF-8");
}

#[test]
fn input_is_limited_by_the_ops_budgets() {
    let budgets = Budgets::default();
    assert_eq!(io::limit("smiles", &budgets), budgets.max_text_bytes);
    assert_eq!(io::limit("reshiki", &budgets), budgets.max_text_bytes);
    let cdx = io::limit("cdx", &budgets);
    assert!(cdx.div_ceil(3) * 4 <= budgets.max_cdx_base64);
    assert!(cdx >= budgets.max_text_bytes);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("big.smi");
    std::fs::write(&path, b"CCCC").unwrap();
    assert_eq!(io::read_input(Some(&path), 4).unwrap(), b"CCCC");
    assert_eq!(
        io::read_input(Some(&path), 3).unwrap_err(),
        "input exceeds 3 bytes"
    );
    assert_eq!(io::text("cdx", vec![0xff, 0]).unwrap(), "/wA=");
    assert!(
        io::text("mol", vec![0xff])
            .unwrap_err()
            .starts_with("The file is not valid UTF-8: ")
    );
}

#[test]
fn output_files_are_kept_without_force() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("out.mol");
    io::write_output(&path, b"first", false).unwrap();
    let kept = io::write_output(&path, b"second", false).unwrap_err();
    assert_eq!(
        kept,
        format!("{} exists; pass --force to replace", path.display())
    );
    assert_eq!(std::fs::read(&path).unwrap(), b"first");
    io::write_output(&path, b"third", true).unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), b"third");
    let missing = dir.path().join("missing").join("out.mol");
    assert!(io::write_output(&missing, b"x", false).is_err());
    let names: Vec<_> = std::fs::read_dir(dir.path())
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert_eq!(names, ["out.mol"], "no temporary file is left behind");
}

/// Fails every write when `on_write`, and every flush, counting the flushes.
struct Broken {
    on_write: bool,
    flushes: usize,
}

impl Write for Broken {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        if self.on_write {
            Err(std::io::Error::other("closed"))
        } else {
            Ok(bytes.len())
        }
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.flushes += 1;
        Err(std::io::Error::other("closed"))
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn output_write_and_flush_errors_fail_with_one_line() {
    for on_write in [true, false] {
        for name in ["help", "info"] {
            let mut out = Broken {
                on_write,
                flushes: 0,
            };
            let mut err = Vec::new();
            let args = vec![OsString::from(name)];
            let code = run_with(args, &mut out, &mut err).await;
            assert_eq!(code, FAILURE, "{name}, on_write {on_write}");
            assert_eq!(out.flushes, 1, "{name}, on_write {on_write}");
            let err = String::from_utf8(err).unwrap();
            assert_eq!(err.lines().count(), 1, "{err}");
            assert!(err.starts_with("reshiki: could not write output:"), "{err}");
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn compose_input_errors_exit_1() {
    use reshiki_agent::ops::compose::{NO_DRAWING, REPLACE_IDS};
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("proposal.json");
    let compose = |path: &std::path::Path| -> Vec<OsString> {
        vec!["compose".into(), path.into(), "--to".into(), "svg".into()]
    };
    std::fs::write(&path, b"{\"explanation\": ").unwrap();
    let (code, out, err) = call_os(compose(&path)).await;
    assert_eq!(code, FAILURE, "{err}");
    assert!(out.is_empty());
    assert!(
        err.starts_with("reshiki: error: PROPOSAL is not valid JSON: EOF while parsing"),
        "{err}"
    );
    let proposal = |replace_ids: Value| {
        json!({
            "explanation": "", "replace_ids": replace_ids, "molecules": [], "reactions": [],
            "composition": {"arrangement": "rows", "columns": 2, "width_pt": 540, "preserve_details": false},
            "sketch": null,
        })
    };
    for (replace_ids, message) in [(json!([1]), REPLACE_IDS), (json!([]), NO_DRAWING)] {
        std::fs::write(&path, proposal(replace_ids).to_string()).unwrap();
        let (code, out, err) = call_os(compose(&path)).await;
        assert_eq!(code, FAILURE, "{err}");
        assert!(out.is_empty());
        assert_eq!(
            err,
            format!("reshiki: error[invalid_arguments]: {message}\n")
        );
    }
    let (code, _, err) = call_os(compose(&dir.path().join("missing.json"))).await;
    assert_eq!(code, FAILURE, "{err}");
    assert!(err.starts_with("reshiki: error: cannot read "), "{err}");
}

#[tokio::test(flavor = "multi_thread")]
async fn stereochemistry_limit_reaches_stderr_with_the_shared_message() {
    let smiles = format!("{}O", "N[C@@H](C)C(=O)".repeat(400));
    let (code, out, err) = call(&["analyze", "--smiles", &smiles]).await;
    assert_eq!(code, FAILURE, "{err}");
    assert!(out.is_empty(), "{out}");
    assert_eq!(
        err,
        "reshiki: error[failed]: This structure has too much stereochemistry to process · Try a shorter chain or a fragment\n"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn binary_output_never_goes_to_a_terminal() {
    for tokens in [
        &["render", "--smiles", "C", "--to", "png"][..],
        &["pieces", "render", "unused.reshiki-piece", "--to", "png"],
        &["compose", "-", "--to", "pdf"],
        &["convert", "--smiles", "C", "--to", "png"],
    ] {
        let args: Vec<OsString> = tokens.iter().map(OsString::from).collect();
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let parsed = super::parse(&args, &mut err);
        let code = execute(parsed, &mut out, &mut err, true).await;
        assert_eq!(code, USAGE, "{tokens:?}");
        assert!(out.is_empty(), "{tokens:?}");
        assert_eq!(
            String::from_utf8(err).unwrap(),
            "reshiki: refusing to write binary data to a terminal; use -o FILE\n"
        );
    }
}

#[cfg(feature = "xtb")]
const JSON_HELP_GOLDEN: &str =
    include_str!("../../tests/fixtures/agent-contract/cli-help-xtb.json");
#[cfg(all(not(feature = "xtb"), feature = "mlip"))]
const JSON_HELP_GOLDEN: &str =
    include_str!("../../tests/fixtures/agent-contract/cli-help-mlip.json");
#[cfg(not(any(feature = "xtb", feature = "mlip")))]
const JSON_HELP_GOLDEN: &str = include_str!("../../tests/fixtures/agent-contract/cli-help.json");
#[cfg(feature = "xtb")]
const HELP_OVERVIEW_GOLDEN: &str = include_str!("../../tests/fixtures/cli-help/help-xtb.txt");
#[cfg(all(not(feature = "xtb"), feature = "mlip"))]
const HELP_OVERVIEW_GOLDEN: &str = include_str!("../../tests/fixtures/cli-help/help-mlip.txt");
#[cfg(not(any(feature = "xtb", feature = "mlip")))]
const HELP_OVERVIEW_GOLDEN: &str = include_str!("../../tests/fixtures/cli-help/help.txt");

const HELP_GOLDENS: &[(&str, &str)] = &[
    ("help", HELP_OVERVIEW_GOLDEN),
    (
        "convert",
        include_str!("../../tests/fixtures/cli-help/convert.txt"),
    ),
    (
        "render",
        include_str!("../../tests/fixtures/cli-help/render.txt"),
    ),
    #[cfg(not(feature = "desktop-lite"))]
    (
        "render-orbital",
        include_str!("../../tests/fixtures/cli-help/render-orbital.txt"),
    ),
    (
        "compose",
        include_str!("../../tests/fixtures/cli-help/compose.txt"),
    ),
    (
        "analyze",
        include_str!("../../tests/fixtures/cli-help/analyze.txt"),
    ),
    (
        "reactions",
        include_str!("../../tests/fixtures/cli-help/reactions.txt"),
    ),
    (
        "predict-nmr",
        include_str!("../../tests/fixtures/cli-help/predict-nmr.txt"),
    ),
    (
        "export-input",
        include_str!("../../tests/fixtures/cli-help/export-input.txt"),
    ),
    (
        "name",
        include_str!("../../tests/fixtures/cli-help/name.txt"),
    ),
    #[cfg(feature = "xtb")]
    (
        "calc",
        include_str!("../../tests/fixtures/cli-help/calc.txt"),
    ),
    #[cfg(feature = "xtb")]
    (
        "conformers",
        include_str!("../../tests/fixtures/cli-help/conformers.txt"),
    ),
    #[cfg(any(feature = "xtb", feature = "mlip"))]
    (
        "download-model",
        include_str!("../../tests/fixtures/cli-help/download-model.txt"),
    ),
    #[cfg(any(feature = "xtb", feature = "mlip"))]
    (
        "simulate",
        include_str!("../../tests/fixtures/cli-help/simulate.txt"),
    ),
    #[cfg(any(feature = "xtb", feature = "mlip"))]
    (
        "crystal-search",
        include_str!("../../tests/fixtures/cli-help/crystal-search.txt"),
    ),
    #[cfg(any(feature = "xtb", feature = "mlip"))]
    ("ts", include_str!("../../tests/fixtures/cli-help/ts.txt")),
    #[cfg(feature = "xtb")]
    (
        "scheme",
        include_str!("../../tests/fixtures/cli-help/scheme.txt"),
    ),
    #[cfg(feature = "xtb")]
    (
        "path-orbitals",
        include_str!("../../tests/fixtures/cli-help/path-orbitals.txt"),
    ),
    (
        "pieces",
        include_str!("../../tests/fixtures/cli-help/pieces.txt"),
    ),
    (
        "info",
        include_str!("../../tests/fixtures/cli-help/info.txt"),
    ),
    (
        "tools",
        include_str!("../../tests/fixtures/cli-help/tools.txt"),
    ),
    (
        "schema",
        include_str!("../../tests/fixtures/cli-help/schema.txt"),
    ),
    #[cfg(not(feature = "desktop-lite"))]
    (
        "skill",
        include_str!("../../tests/fixtures/cli-help/skill.txt"),
    ),
];

fn assert_help_golden(actual: &str, golden: &str, case: &str) {
    // The goldens use LF; normalize a CRLF checkout without changing CLI output.
    let mut golden = golden.replace("\r\n", "\n");
    if cfg!(feature = "desktop-lite") {
        golden = golden
            .split_inclusive('\n')
            .filter(|line| !line.starts_with("  skill "))
            .collect::<String>()
            .replace("reshiki --mcp", "full ReShiki's --mcp")
            .replace("reshiki --cli", "reshiki-lite --cli");
    }
    assert_eq!(actual, golden, "{case}");
}

#[test]
fn convert_help_lists_all_label_formats() {
    let help = help(commands::find("convert"));
    let (_, labels) = help
        .split_once("  --nucleus NUCLEUS --labels FORMAT\n")
        .unwrap();
    let (labels, _) = labels.split_once("\n  --").unwrap();
    for format in ["value", "numbers", "ppm", "both"] {
        assert!(
            labels.split_whitespace().any(|word| word == format),
            "missing {format} in --labels help"
        );
    }
}

#[test]
fn help_builders_match_golden_text() {
    assert_help_golden(&help(None), HELP_OVERVIEW_GOLDEN, "help");
    for &(name, golden) in HELP_GOLDENS {
        assert_help_golden(&help(commands::find(name)), golden, name);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn help_commands_match_golden_stdout() {
    let (code, out, err) = call(&["help"]).await;
    assert_eq!(code, SUCCESS, "help");
    assert!(err.is_empty(), "help: {err}");
    assert_help_golden(&out, HELP_OVERVIEW_GOLDEN, "help");
    for &(name, golden) in HELP_GOLDENS {
        let (code, out, err) = call(&["help", name]).await;
        assert_eq!(code, SUCCESS, "help {name}");
        assert!(err.is_empty(), "help {name}: {err}");
        assert_help_golden(&out, golden, name);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn name_json_reports_relative_ring_alternatives() {
    let smiles = "C[C@H]1C[C@@H](C)C1";
    let (code, out, err) = call(&["name", "--smiles", smiles, "--json"]).await;
    assert_eq!(code, SUCCESS, "{err}");
    let result: Value = serde_json::from_str(out.trim()).unwrap();
    assert_eq!(result["value"]["name"], "(1s,3s)-1,3-dimethylcyclobutane");
    assert_eq!(
        result["value"]["alternatives"],
        json!([{
            "name": "cis-1,3-dimethylcyclobutane",
            "status": "not_preferred",
            "reason": "relative_ring_stereo",
        }])
    );
    let parsed = crate::naming::resolve_name(
        "cis-1,3-dimethylcyclobutane",
        crate::naming::Cancel::default(),
    )
    .await
    .unwrap();
    assert_eq!(
        parsed.canonical_smiles,
        crate::naming::canonical_smiles(smiles).unwrap()
    );
    let (code, out, err) = call(&["name", "--smiles", smiles]).await;
    assert_eq!(code, SUCCESS, "{err}");
    assert_eq!(out, "(1s,3s)-1,3-dimethylcyclobutane\n");
}

#[tokio::test(flavor = "multi_thread")]
async fn name_json_reports_endo_exo_alternatives() {
    for (smiles, primary, alternative) in [
        (
            "O[C@H]1C[C@@H]2CC[C@H]1C2",
            "(1S,2S,4R)-bicyclo[2.2.1]heptan-2-ol",
            "bicyclo[2.2.1]heptan-2-exo-ol",
        ),
        (
            "O[C@@H]1C[C@@H]2CC[C@H]1C2",
            "(1S,2R,4R)-bicyclo[2.2.1]heptan-2-ol",
            "bicyclo[2.2.1]heptan-2-endo-ol",
        ),
        (
            "CN1[C@@H]2CC[C@H]1C[C@@H](O)C2",
            "(1R,3r,5S)-8-methyl-8-azabicyclo[3.2.1]octan-3-ol",
            "8-methyl-8-azabicyclo[3.2.1]octan-3-endo-ol",
        ),
        (
            "CN1[C@@H]2CC[C@H]1C[C@H](O)C2",
            "(1R,3s,5S)-8-methyl-8-azabicyclo[3.2.1]octan-3-ol",
            "8-methyl-8-azabicyclo[3.2.1]octan-3-exo-ol",
        ),
    ] {
        let (code, out, err) = call(&["name", "--smiles", smiles, "--json"]).await;
        assert_eq!(code, SUCCESS, "{err}");
        let result: Value = serde_json::from_str(out.trim()).unwrap();
        assert_eq!(result["value"]["name"], primary);
        assert_eq!(result["value"]["status"], "preferred");
        assert_eq!(result["value"]["preferred"], true);
        assert_eq!(
            result["value"]["alternatives"],
            json!([{
                "name": alternative,
                "status": "not_preferred",
                "reason": "endo_exo_stereo",
            }]),
            "{smiles}"
        );
    }
}

/// A picture ReShiki exported gives back the drawing inside it; one without
/// a drawing says so, where it used to fail as invalid UTF-8 or SMILES.
#[tokio::test(flavor = "multi_thread")]
async fn pictures_convert_from_the_editable_drawing_inside_them() {
    use crate::{
        document::{Document, Point},
        export::{self, Background},
    };
    let mut doc = Document::default();
    let carbon = doc.add_atom("C", Point::default());
    let oxygen = doc.add_atom("O", Point::new(40., 0.));
    doc.add_bond(carbon, oxygen, 1, "plain");
    let engine = crate::engine::LocalEngine::in_process();
    let directory = tempfile::tempdir().unwrap();
    for format in ["png", "svg", "pdf"] {
        for editable in [true, false] {
            let picture = export::publication(
                &engine,
                doc.clone(),
                format,
                false,
                editable,
                Background::Canvas,
                72,
                export::FILE_PIXELS,
            )
            .await
            .unwrap();
            let path = directory.path().join(format!("picture.{format}"));
            std::fs::write(&path, picture.bytes).unwrap();
            for command in ["convert", "name"] {
                let mut tokens = vec![command.into(), path.clone().into_os_string()];
                if command == "convert" {
                    tokens.extend(["--to".into(), "smiles".into()]);
                }
                let (code, out, err) = call_os(tokens).await;
                if editable {
                    assert_eq!(code, SUCCESS, "{command} {format}: {err}");
                    let expected = if command == "convert" {
                        "CO"
                    } else {
                        "methanol"
                    };
                    assert_eq!(out.trim(), expected, "{command} {format}");
                } else {
                    assert_eq!(code, FAILURE, "{command} {format}");
                    assert_eq!(
                        err, "reshiki: error: This picture has no ReShiki drawing inside\n",
                        "{command} {format}"
                    );
                }
            }
        }
    }
}

#[tokio::test]
async fn pieces_check_reports_each_file_and_fails_on_any_error() {
    let good = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/crates/model/src/equipment/fixtures/rbf-300-29.reshiki-piece"
    );
    let folder = tempfile::tempdir().unwrap();
    let bad = folder.path().join("bad.reshiki-piece");
    std::fs::write(&bad, r#"{"format": "theme"}"#).unwrap();
    let (code, out, err) = call(&["pieces", "check", good]).await;
    assert_eq!((code, err.as_str()), (SUCCESS, ""));
    let value: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(value["pieces"][0]["ok"], true);
    assert_eq!(value["pieces"][0]["id"], "reshiki/rbf-300-29");
    assert_eq!(value["pieces"][0]["hash"].as_str().unwrap().len(), 64);
    let (code, out, err) = call(&["pieces", "check", good, bad.to_str().unwrap()]).await;
    assert_eq!(code, FAILURE);
    assert_eq!(err, "reshiki: error: 1 of 2 piece files did not pass\n");
    let value: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(
        value["pieces"][1]["error"],
        "This is not a ReShiki piece file."
    );
    for (tokens, message) in [
        (
            &["pieces"][..],
            "pieces needs a subcommand: check or render",
        ),
        (
            &["pieces", "list"],
            "unknown pieces subcommand `list`; the subcommands are check and render",
        ),
        (&["pieces", "check"], "pieces check needs at least one FILE"),
        (
            &["pieces", "check", "--json", good],
            "unknown option `--json`",
        ),
    ] {
        let (code, out, err) = call(tokens).await;
        assert_eq!((code, out.as_str()), (USAGE, ""), "{tokens:?}");
        assert_eq!(err, format!("{USAGE_PREFIX}{message}\n"));
    }
}

const BUILTIN_PIECE: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/assets/pieces/rbf-300-29.reshiki-piece"
);

#[tokio::test]
async fn pieces_render_writes_svg_to_stdout_and_honors_dark() {
    let (code, light, err) = call(&["pieces", "render", BUILTIN_PIECE]).await;
    assert_eq!(code, SUCCESS, "{err}");
    assert!(light.starts_with("<svg ") && light.contains("<path "));

    let (code, dark, err) = call(&[
        "pieces",
        "render",
        BUILTIN_PIECE,
        "--dark",
        "--to",
        "svg",
        "-o",
        "-",
    ])
    .await;
    assert_eq!(code, SUCCESS, "{err}");
    assert!(dark.starts_with("<svg ") && dark.contains("<path "));
    assert_ne!(light, dark);
}

#[tokio::test]
async fn pieces_render_refuses_a_dark_png() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("dark.png");
    let (code, _, err) = call(&[
        "pieces",
        "render",
        BUILTIN_PIECE,
        "--to",
        "png",
        "--dark",
        "-o",
        path.to_str().unwrap(),
    ])
    .await;
    assert_eq!(code, 1, "{err}");
    assert!(err.contains("--dark needs --to svg"), "{err}");
    assert!(!path.exists());
}

#[tokio::test]
async fn pieces_render_writes_png_and_respects_force() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("preview.png");
    let args = [
        "pieces",
        "render",
        BUILTIN_PIECE,
        "--to",
        "png",
        "-o",
        path.to_str().unwrap(),
    ];
    let (code, out, err) = call(&args).await;
    assert_eq!(code, SUCCESS, "{err}");
    assert!(out.is_empty());
    assert!(
        std::fs::read(&path)
            .unwrap()
            .starts_with(b"\x89PNG\r\n\x1a\n")
    );

    std::fs::write(&path, b"existing output").unwrap();
    let (code, out, err) = call(&args).await;
    assert_eq!(code, FAILURE);
    assert!(out.is_empty());
    assert!(err.contains("exists; pass --force to replace"), "{err}");
    assert_eq!(std::fs::read(&path).unwrap(), b"existing output");

    let (code, out, err) = call(&[args.as_slice(), &["--force"]].concat()).await;
    assert_eq!(code, SUCCESS, "{err}");
    assert!(out.is_empty());
    assert!(
        std::fs::read(&path)
            .unwrap()
            .starts_with(b"\x89PNG\r\n\x1a\n")
    );
}

#[tokio::test]
async fn pieces_render_reports_the_piece_check_error() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("bad.reshiki-piece");
    std::fs::write(&path, r#"{"format": "theme"}"#).unwrap();
    let (code, out, err) = call(&["pieces", "render", path.to_str().unwrap()]).await;
    assert_eq!((code, out.as_str()), (FAILURE, ""));
    assert_eq!(err, "reshiki: error: This is not a ReShiki piece file.\n");
}

const WATER_XYZ: &str = "3\nwater\nO 0 0 0\nH 0.9572 0 0\nH -0.2399872 0.9266272 0\n";

#[test]
fn export_input_parses_defaults_and_orca_composite_template() {
    use reshiki_io::qc_input::{Job, Program};
    let Command::ExportInput(command) =
        parsed(&["export-input", "water.xyz", "--program", "gaussian"]).unwrap()
    else {
        panic!("expected export-input");
    };
    assert_eq!(command.input, PathBuf::from("water.xyz"));
    assert_eq!(
        (command.program, command.job),
        (Program::Gaussian, Job::OptFreq)
    );
    assert_eq!(command.method, "B3LYP-D3BJ");
    assert_eq!(command.basis, "def2-SVP");
    assert_eq!((command.charge, command.multiplicity), (0, 1));
    assert_eq!((command.cores, command.memory_gb), (8, 16));
    assert_eq!(command.title, None);
    assert_eq!(command.output, Output::Stdout);
    assert_eq!(
        (command.reactant, command.product, command.hessian),
        (None, None, None)
    );
    let Command::ExportInput(command) = parsed(&[
        "export-input",
        "water.xyz",
        "--program",
        "orca",
        "--template",
        "2",
    ])
    .unwrap() else {
        panic!("expected export-input");
    };
    assert_eq!(command.method, "r2SCAN-3c");
    assert!(command.basis.is_empty());
    assert_eq!(command.program, Program::Orca);
}

#[test]
fn export_input_parses_transition_state_paths() {
    use reshiki_io::qc_input::Job;
    let endpoints = ["--reactant", "reactant.xyz", "--product", "product.xyz"];
    for (program, job, expected, has_endpoints, options) in [
        ("gaussian", "qst2", Job::Qst2, true, &[][..]),
        ("gaussian", "qst3", Job::Qst3, true, &[][..]),
        (
            "orca",
            "neb-ts",
            Job::NebTs,
            true,
            &["--out", "job.inp"][..],
        ),
        (
            "orca",
            "ts",
            Job::TransitionState,
            false,
            &["--hessian", "ts.hess", "--out", "job.inp"],
        ),
        (
            "orca",
            "irc",
            Job::Irc,
            false,
            &["--hessian", "ts.hess", "--out", "job.inp"],
        ),
    ] {
        let tokens = [
            &["export-input", "--program", program, "--job", job, "ts.xyz"][..],
            if has_endpoints { &endpoints[..] } else { &[] },
            options,
        ]
        .concat();
        let Command::ExportInput(command) = parsed(&tokens).unwrap() else {
            panic!("expected export-input");
        };
        assert_eq!(command.job, expected);
        assert_eq!(
            command.reactant,
            has_endpoints.then(|| PathBuf::from("reactant.xyz"))
        );
        assert_eq!(
            command.product,
            has_endpoints.then(|| PathBuf::from("product.xyz"))
        );
        assert_eq!(
            command.hessian,
            options
                .contains(&"--hessian")
                .then(|| PathBuf::from("ts.hess"))
        );
    }
}

#[test]
fn export_input_rejects_invalid_options_before_reading() {
    for (options, message) in [
        (
            &["--job", "qst2"][..],
            "QST2 requires --reactant and --product",
        ),
        (
            &["--job", "qst3", "--reactant", "missing-reactant.xyz"],
            "QST3 requires --product",
        ),
        (
            &["--reactant", "missing-reactant.xyz"],
            "--reactant and --product require Gaussian qst2/qst3 or ORCA neb-ts",
        ),
        (
            &["--job", "opt", "--product", "missing-product.xyz"],
            "--reactant and --product require Gaussian qst2/qst3 or ORCA neb-ts",
        ),
        (
            &["--job", "ts", "--hessian", "missing.hess"],
            "--hessian requires --program orca with --job ts or irc",
        ),
        (
            &["--job", "invalid"],
            &format!("Unknown --job. See {PROGRAM} --cli help export-input."),
        ),
        (&["--template", "0"], "--template must be from 1 to 3"),
        (&["--template", "4"], "--template must be from 1 to 3"),
        (
            &["--template", "2"],
            "r2SCAN-3c opt+freq is available only for ORCA",
        ),
        (
            &["--template", "1", "--method", "HF", "--basis", "STO-3G"],
            "--template cannot be combined with --method or --basis",
        ),
        (
            &["--method", "HF"],
            "--method and --basis must be given together",
        ),
        (
            &["--basis", "STO-3G"],
            "--method and --basis must be given together",
        ),
        (&["--cores", "-1"], "--cores must be a whole number"),
        (&["--charge", "0.5"], "--charge must be a whole number"),
        (
            &["--cores", "2", "--cores", "3"],
            "--cores given more than once",
        ),
        (&["--out", ""], "--out needs a file path"),
    ] {
        let tokens = [
            &["export-input", "missing.xyz", "--program", "gaussian"][..],
            options,
        ]
        .concat();
        assert_eq!(parsed(&tokens), Err(message.into()), "{tokens:?}");
    }
    assert_eq!(
        parsed(&["export-input"]),
        Err("export-input needs INPUT.xyz".into())
    );
    assert_eq!(
        parsed(&["export-input", "water.xyz"]),
        Err("--program must be gaussian, orca, gamess or xyz".into())
    );
}

#[tokio::test]
async fn export_input_rejects_misplaced_endpoints_before_reading() {
    for (program, job) in [
        ("orca", "ts"),
        ("orca", "irc"),
        ("orca", "qst2"),
        ("gaussian", "ts"),
        ("gaussian", "irc"),
        ("gaussian", "neb-ts"),
        ("gamess", "ts"),
        ("xyz", "ts"),
    ] {
        for flag in ["--reactant", "--product"] {
            let (code, out, err) = call(&[
                "export-input",
                "missing-input.xyz",
                "--program",
                program,
                "--job",
                job,
                flag,
                "missing-endpoint.xyz",
            ])
            .await;
            assert_eq!((code, out.as_str()), (USAGE, ""), "{program} {job}: {err}");
            assert!(
                err.contains("--reactant and --product require Gaussian qst2/qst3 or ORCA neb-ts"),
                "{err}"
            );
        }
    }
}

#[tokio::test]
async fn export_input_help_explains_endpoint_jobs_and_atom_indices() {
    let (code, out, err) = call(&["help", "export-input"]).await;
    assert_eq!((code, err.as_str()), (SUCCESS, ""));
    let help = out.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(help.contains("Endpoint files are only for Gaussian qst2/qst3 and ORCA neb-ts."));
    assert!(help.contains("Corresponding atoms must have the same index in every structure."));
}

#[tokio::test]
async fn export_input_rejects_misplaced_hessian_and_missing_companion_destination() {
    for (options, message) in [
        (
            &["--job", "opt-freq", "--hessian", "missing.hess"][..],
            "--hessian requires --program orca with --job ts or irc",
        ),
        (
            &["--job", "ts", "--hessian", "missing.hess"],
            "use --out PATH to write the main input and its companion files",
        ),
        (
            &["--job", "neb-ts", "--product", "missing-product.xyz"],
            "NEB-TS requires --reactant",
        ),
        (
            &[
                "--job",
                "neb-ts",
                "--reactant",
                "missing-reactant.xyz",
                "--product",
                "missing-product.xyz",
                "--out",
                "-",
            ],
            "use --out PATH to write the main input and its companion files",
        ),
    ] {
        let tokens = [
            &["export-input", "missing.xyz", "--program", "orca"][..],
            options,
        ]
        .concat();
        let (code, out, err) = call(&tokens).await;
        assert_eq!((code, out.as_str()), (USAGE, ""));
        assert!(err.contains(message), "{tokens:?}: {err}");
    }
}

#[tokio::test]
async fn export_input_writes_gaussian_qst_sections_in_order() {
    let directory = tempfile::tempdir().unwrap();
    let input = directory.path().join("ts.xyz");
    let reactant = directory.path().join("reactant.xyz");
    let product = directory.path().join("product.xyz");
    std::fs::write(&input, WATER_XYZ).unwrap();
    std::fs::write(
        &reactant,
        "3\nreactant\nO 1 0 0\nH 1 1 0\nH 1 0 1\ninvalid second frame\n",
    )
    .unwrap();
    std::fs::write(
        &product,
        "3\nProperties=pos:R:3:species:S:1\n2 0 0 O\n2 1 0 H\n2 0 1 H\ninvalid second frame\n",
    )
    .unwrap();
    for (job, keyword, count) in [
        ("qst2", "Opt=(QST2,Tight) Freq", 2),
        ("qst3", "Opt=(QST3,Tight) Freq", 3),
    ] {
        let (code, out, err) = call(&[
            "export-input",
            "--program",
            "gaussian",
            "--job",
            job,
            "--reactant",
            reactant.to_str().unwrap(),
            "--product",
            product.to_str().unwrap(),
            input.to_str().unwrap(),
        ])
        .await;
        assert_eq!((code, err.as_str()), (SUCCESS, ""));
        assert!(out.contains(keyword), "{out}");
        let sections: Vec<_> = out.split("\n\n").collect();
        assert_eq!(sections[1], "ts reactant");
        assert!(sections[2].contains("1.00000000"));
        assert_eq!(sections[3], "ts product");
        assert!(sections[4].contains("2.00000000"));
        if count == 3 {
            assert_eq!(sections[5], "ts TS guess");
            assert!(sections[6].contains("0.95720000"));
        }
        assert_eq!(out.lines().filter(|line| *line == "0 1").count(), count);
    }

    for bad_product in [
        "2\nproduct\nO 0 0 0\nH 1 0 0\n",
        "3\nproduct\nH 0 0 0\nO 1 0 0\nH 1 1 0\n",
    ] {
        std::fs::write(&product, bad_product).unwrap();
        let (code, out, err) = call(&[
            "export-input",
            input.to_str().unwrap(),
            "--program",
            "gaussian",
            "--job",
            "qst2",
            "--reactant",
            reactant.to_str().unwrap(),
            "--product",
            product.to_str().unwrap(),
        ])
        .await;
        assert_eq!((code, out.as_str()), (FAILURE, ""));
        assert!(
            err.contains("must list the same atoms in the same order"),
            "{err}"
        );
    }
}

#[tokio::test]
async fn export_input_writes_orca_neb_ts_with_safe_companion_names() {
    let directory = tempfile::tempdir().unwrap();
    let input = directory.path().join("ts.xyz");
    let reactant = directory.path().join("reactant.xyz");
    let product = directory.path().join("product.xyz");
    #[cfg(unix)]
    let name = "Job.1-\"反+ path.inp";
    #[cfg(not(unix))]
    let name = "Job.1-!反+ path.inp";
    let output = directory.path().join(name);
    std::fs::write(&input, WATER_XYZ).unwrap();
    std::fs::write(&reactant, WATER_XYZ.replace("O 0 0 0", "O 1 0 0")).unwrap();
    std::fs::write(&product, WATER_XYZ.replace("O 0 0 0", "O 2 0 0")).unwrap();
    let mut args = [
        "export-input",
        input.to_str().unwrap(),
        "--program",
        "orca",
        "--job",
        "neb-ts",
        "--reactant",
        reactant.to_str().unwrap(),
        "--product",
        product.to_str().unwrap(),
        "--out",
        output.to_str().unwrap(),
    ];
    let (code, out, err) = call(&args).await;
    assert_eq!((code, out.as_str(), err.as_str()), (SUCCESS, "", ""));
    let text = std::fs::read_to_string(&output).unwrap();
    for expected in [
        " NEB-TS Freq TightSCF\n",
        "NEB_End_XYZFile \"Job.1-____path_product_input.xyz\"",
        "NEB_TS_XYZFile \"Job.1-____path_ts.xyz\"",
    ] {
        assert!(text.contains(expected), "{text}");
    }
    let (_, inline) = text.split_once("* xyz 0 1\n").unwrap();
    assert!(inline.lines().next().unwrap().contains("1.00000000"));
    let product =
        std::fs::read_to_string(output.with_file_name("Job.1-____path_product_input.xyz")).unwrap();
    assert!(product.lines().nth(2).unwrap().contains("2.00000000"));
    let guess = std::fs::read_to_string(output.with_file_name("Job.1-____path_ts.xyz")).unwrap();
    assert!(guess.lines().nth(3).unwrap().contains("0.95720000"));

    let unusable = directory.path().join(" +反.inp");
    *args.last_mut().unwrap() = unusable.to_str().unwrap();
    let (code, out, err) = call(&args).await;
    assert_eq!((code, out.as_str()), (FAILURE, ""), "{err}");
    assert!(err.contains("for ORCA companion files"), "{err}");
    assert!(!unusable.exists());
}

#[tokio::test]
async fn export_input_writes_orca_ts_and_irc_with_imported_hessian() {
    use reshiki_io::{qc_input, qcdata::Frame};
    let directory = tempfile::tempdir().unwrap();
    let input = directory.path().join("ts.xyz");
    let hessian = directory.path().join("source.hess");
    let frame = Frame {
        numbers: vec![1, 1],
        positions_angstrom: vec![[0.0, 0.0, 0.0], [0.75, 0.0, 0.0]],
        charge: 1,
        multiplicity: 2,
        isotopes: vec![],
        masses_amu: vec![],
        drawing_atoms: vec![],
    };
    let values: Vec<_> = (0_i32..6)
        .flat_map(|row| {
            (0..6).map(move |column| f64::from(row.min(column) * 6 + row.max(column) - 18) / 16.0)
        })
        .collect();
    std::fs::write(&input, "2\nTS guess\nH 0 0 0\nH 0.75 0 0\n").unwrap();
    let mut source_frame = frame.clone();
    source_frame.positions_angstrom[1][0] += 0.0008;
    std::fs::write(
        &hessian,
        qc_input::write_orca_hess(&source_frame, &values).unwrap(),
    )
    .unwrap();
    for (job, keywords) in [
        (
            "ts",
            "%geom\n  InHess Read\n  InHessName \"ts__xtb.hess\"\nend",
        ),
        (
            "irc",
            "%irc\n  MaxIter 30\n  InitHess read\n  Hess_Filename \"irc__irc.hess\"\nend",
        ),
    ] {
        let output = directory.path().join(format!("{job}+.inp"));
        let (code, out, err) = call(&[
            "export-input",
            input.to_str().unwrap(),
            "--program",
            "orca",
            "--job",
            job,
            "--charge",
            "1",
            "--multiplicity",
            "2",
            "--hessian",
            hessian.to_str().unwrap(),
            "--out",
            output.to_str().unwrap(),
        ])
        .await;
        assert_eq!((code, out.as_str()), (SUCCESS, ""), "{err}");
        assert!(err.contains("Open shell:"));
        assert_eq!(err.contains("supplied IRC Hessian"), job == "irc");
        let text = std::fs::read_to_string(&output).unwrap();
        assert!(
            text.contains("# TS guess from the Hessian file source.hess (ReShiki "),
            "{text}"
        );
        assert!(text.contains("* xyz 1 2\n"), "{text}");
        assert!(text.contains(keywords), "{text}");
        let suffix = if job == "irc" { "irc" } else { "xtb" };
        let companion =
            std::fs::read_to_string(output.with_file_name(format!("{job}__{suffix}.hess")))
                .unwrap();
        assert_eq!(
            qc_input::read_orca_hess(&companion, &frame).unwrap(),
            values
        );
    }
}

#[tokio::test]
async fn export_input_rejects_hessians_with_missing_or_mismatched_atoms() {
    use reshiki_io::qc_input;

    let directory = tempfile::tempdir().unwrap();
    let input = directory.path().join("ts.xyz");
    let hessian = directory.path().join("source.hess");
    let output = directory.path().join("job.inp");
    let frame = qc_input::parse_xyz(WATER_XYZ).unwrap();
    let text = qc_input::write_orca_hess(&frame, &[0.0; 81]).unwrap();
    let (matrix, atoms) = text.split_once("$atoms\n").unwrap();
    let mut atom_lines = atoms.lines().skip(1);
    let oxygen = atom_lines.next().unwrap();
    let first_hydrogen = atom_lines.next().unwrap();
    let second_hydrogen = atom_lines.next().unwrap();
    for (xyz, atom_block, message) in [
        (WATER_XYZ, "$end\n".into(), "no $atoms section"),
        (
            WATER_XYZ,
            format!("$atoms\n2\n{oxygen}\n{first_hydrogen}\n$end\n"),
            "Atom count mismatch",
        ),
        (
            WATER_XYZ,
            format!("$atoms\n3\n{first_hydrogen}\n{oxygen}\n{second_hydrogen}\n$end\n"),
            "Atom 1 element mismatch",
        ),
        (
            WATER_XYZ,
            format!("$atoms\n3\n{oxygen}\n{second_hydrogen}\n{first_hydrogen}\n$end\n"),
            "Atom 2 coordinate x mismatch",
        ),
        (
            "3\ntranslated water\nO 1 0 0\nH 1.9572 0 0\nH 0.7600128 0.9266272 0\n",
            format!("$atoms\n{atoms}"),
            "Atom 1 coordinate x mismatch",
        ),
    ] {
        std::fs::write(&input, xyz).unwrap();
        std::fs::write(&hessian, format!("{matrix}{atom_block}")).unwrap();
        let (code, out, err) = call(&[
            "export-input",
            input.to_str().unwrap(),
            "--program",
            "orca",
            "--job",
            "irc",
            "--hessian",
            hessian.to_str().unwrap(),
            "--out",
            output.to_str().unwrap(),
        ])
        .await;
        assert_eq!((code, out.as_str()), (FAILURE, ""), "{err}");
        assert!(
            err.contains("source.hess") && err.contains(message),
            "{err}"
        );
        assert!(!output.exists());
        assert!(!output.with_file_name("job_xtb.hess").exists());
    }
}

#[tokio::test]
async fn export_input_reports_bad_hessians_without_writing_output() {
    let directory = tempfile::tempdir().unwrap();
    let input = directory.path().join("ts.xyz");
    let hessian = directory.path().join("bad.hess");
    let output = directory.path().join("job.inp");
    std::fs::write(&input, "1\nTS guess\nHe 0 0 0\n").unwrap();
    for (text, message) in [
        ("$hessian\n9\n$end\n", "dimension"),
        (
            "$hessian\n3\n0 1 2\n0 NaN 0 0\n1 0 1 0\n2 0 0 1\n$end\n",
            "finite",
        ),
        (
            "$hessian\n3\n0 1 2\n0 1 2 0\n1 0 1 0\n2 0 0 1\n$atoms\n1\nHe 4 0 0 0\n$end\n",
            "asymmetric",
        ),
        ("$orca_hessian_file\n$end\n", "$hessian"),
    ] {
        std::fs::write(&hessian, text).unwrap();
        let (code, out, err) = call(&[
            "export-input",
            input.to_str().unwrap(),
            "--program",
            "orca",
            "--job",
            "ts",
            "--hessian",
            hessian.to_str().unwrap(),
            "--out",
            output.to_str().unwrap(),
        ])
        .await;
        assert_eq!((code, out.as_str()), (FAILURE, ""));
        assert!(err.contains("bad.hess") && err.contains(message), "{err}");
        assert!(!output.exists());
        assert!(!output.with_file_name("job_xtb.hess").exists());
    }
}

#[tokio::test]
async fn export_input_writes_only_the_first_xyz_frame_to_stdout() {
    let directory = tempfile::tempdir().unwrap();
    let input = directory.path().join("water.xyz");
    std::fs::write(&input, format!("{WATER_XYZ}not a valid second frame\n")).unwrap();
    let (code, out, err) = call(&[
        "export-input",
        input.to_str().unwrap(),
        "--program",
        "gaussian",
    ])
    .await;
    assert_eq!((code, err.as_str()), (SUCCESS, ""));
    assert!(out.contains("%chk=water.chk\n"), "{out}");
    assert!(
        out.contains(
            "#p B3LYP/Def2SVP EmpiricalDispersion=GD3BJ Opt=Tight Freq SCF=Tight\n\nwater\n\n0 1\n"
        ),
        "{out}"
    );
    assert_eq!(
        out.lines().filter(|line| line.starts_with(" H ")).count(),
        2
    );
    assert!(!out.contains("second frame"));
}

#[tokio::test]
async fn export_input_honours_extended_xyz_columns_and_plain_xyz_defaults() {
    let directory = tempfile::tempdir().unwrap();
    let input = directory.path().join("hydrogen.xyz");
    for text in [
        "1\nProperties=species:S:1:charge:R:1:pos:R:3\nH 0.2 0 0 0.74\n",
        "1\nProperties=charge:R:1:pos:R:3:species:S:1\n0.2 0 0 0.74 H\n",
        "1\n\"Properties\"=species:S:1:charge:R:1:pos:R:3\nH 0.2 0 0 0.74\n",
        "1\n\"Properties\"=\"charge:R:1:pos:R:3:species:S:1\"\n0.2 0 0 0.74 H\n",
        "1\nplain XYZ\nH 0 0 0.74\n",
    ] {
        std::fs::write(&input, text).unwrap();
        let (code, out, err) =
            call(&["export-input", input.to_str().unwrap(), "--program", "xyz"]).await;
        assert_eq!((code, err.as_str()), (SUCCESS, ""), "{text}");
        let fields: Vec<_> = out.lines().nth(2).unwrap().split_whitespace().collect();
        assert_eq!(fields[0], "H", "{out}");
        let position: Vec<f64> = fields[1..]
            .iter()
            .map(|value| value.parse().unwrap())
            .collect();
        assert_eq!(position, [0.0, 0.0, 0.74], "{text}");
    }
}

#[tokio::test]
async fn export_input_writes_a_file_and_uses_its_stem_for_checkpoint() {
    let directory = tempfile::tempdir().unwrap();
    let input = directory.path().join("water.xyz");
    let output = directory.path().join("calculation.gjf");
    std::fs::write(&input, WATER_XYZ).unwrap();
    let args = [
        "export-input",
        input.to_str().unwrap(),
        "--program",
        "gaussian",
        "--out",
        output.to_str().unwrap(),
    ];
    let (code, out, err) = call(&args).await;
    assert_eq!((code, out.as_str(), err.as_str()), (SUCCESS, "", ""));
    let written = std::fs::read_to_string(&output).unwrap();
    assert!(written.contains("%chk=calculation.chk\n"));
    assert!(written.contains("\nwater\n"));
    std::fs::write(&output, "existing output").unwrap();
    let (code, out, err) = call(&args).await;
    assert_eq!((code, out.as_str(), err.as_str()), (SUCCESS, "", ""));
    assert_eq!(std::fs::read_to_string(&output).unwrap(), written);
}

#[tokio::test]
async fn export_input_changes_only_the_generated_checkpoint_name() {
    let directory = tempfile::tempdir().unwrap();
    let input = directory.path().join("water.xyz");
    std::fs::write(&input, WATER_XYZ).unwrap();
    let (code, out, err) = call(&[
        "export-input",
        input.to_str().unwrap(),
        "--program",
        "gaussian",
        "--title",
        "molecule.chk reference",
        "--extra",
        "molecule.chk",
    ])
    .await;
    assert_eq!((code, err.as_str()), (SUCCESS, ""));
    assert!(out.contains("\n%chk=water.chk\n"), "{out}");
    assert!(out.contains("\n\nmolecule.chk reference\n\n"), "{out}");
    assert!(
        out.contains("Opt=Tight Freq SCF=Tight molecule.chk\n"),
        "{out}"
    );
}

#[tokio::test]
async fn export_input_sanitizes_generated_file_stems_and_keeps_the_chosen_output_path() {
    let directory = tempfile::tempdir().unwrap();
    let input = directory.path().join("water sample.xyz");
    std::fs::write(&input, WATER_XYZ).unwrap();
    let args = [
        "export-input",
        input.to_str().unwrap(),
        "--program",
        "gaussian",
    ];
    let (code, out, err) = call(&args).await;
    assert_eq!((code, err.as_str()), (SUCCESS, ""));
    assert!(out.contains("%chk=water_sample.chk\n"), "{out}");
    assert!(out.contains("\nwater sample\n"), "{out}");

    for (name, sanitized) in [
        ("calculation sample.gjf", "calculation_sample"),
        #[cfg(unix)]
        (
            "calculation \t\n\u{2003}\u{7}name.gjf",
            "calculation_____name",
        ),
    ] {
        let output = directory.path().join(name);
        let (code, out, err) =
            call(&[&args[..], &["--out", output.to_str().unwrap()][..]].concat()).await;
        assert_eq!((code, out.as_str(), err.as_str()), (SUCCESS, "", ""));
        let written = std::fs::read_to_string(&output).unwrap();
        assert!(
            written.contains(&format!("%chk={sanitized}.chk\n")),
            "{written}"
        );
        assert!(written.contains("\nwater sample\n"), "{written}");
        assert!(!directory.path().join(format!("{sanitized}.gjf")).exists());
    }
}

#[test]
fn export_input_preflights_every_companion_before_writing_any_file() {
    use reshiki_io::qc_input::File;
    let companions = [
        File {
            name: "calculation_product.xyz".into(),
            text: "new product".into(),
        },
        File {
            name: "calculation_ts.xyz".into(),
            text: "new TS guess".into(),
        },
    ];
    for (existing, companion) in companions.iter().enumerate() {
        for main_exists in [false, true] {
            let directory = tempfile::tempdir().unwrap();
            let output = directory.path().join("calculation.inp");
            if main_exists {
                std::fs::write(&output, "existing input").unwrap();
            }
            let existing_path = directory.path().join(&companion.name);
            std::fs::write(&existing_path, "existing companion").unwrap();
            let error = export_input::write_files(&output, "new input", &companions).unwrap_err();
            assert_eq!(
                error,
                format!(
                    "{} already exists; remove it or choose another --out name.",
                    companion.name
                )
            );
            assert_eq!(
                std::fs::read_to_string(&output).ok(),
                main_exists.then(|| "existing input".into())
            );
            assert_eq!(
                std::fs::read_to_string(existing_path).unwrap(),
                "existing companion"
            );
            assert!(
                !directory
                    .path()
                    .join(&companions[1 - existing].name)
                    .exists()
            );
        }
    }
}

#[test]
fn export_input_writes_new_companions_beside_the_chosen_main_path() {
    use reshiki_io::qc_input::File;
    let directory = tempfile::tempdir().unwrap();
    let output = directory.path().join("chosen.inp");
    let companions = [
        File {
            name: "generated_product.xyz".into(),
            text: "new product".into(),
        },
        File {
            name: "generated_ts.xyz".into(),
            text: "new TS guess".into(),
        },
    ];
    std::fs::write(&output, "existing input").unwrap();
    export_input::write_files(&output, "new input", &companions).unwrap();
    assert_eq!(std::fs::read_to_string(&output).unwrap(), "new input");
    for file in &companions {
        assert_eq!(
            std::fs::read_to_string(directory.path().join(&file.name)).unwrap(),
            file.text
        );
    }
}

#[cfg(unix)]
#[test]
fn export_input_preflights_dangling_companion_symlinks() {
    use reshiki_io::qc_input::File;
    let directory = tempfile::tempdir().unwrap();
    let output = directory.path().join("calculation.inp");
    let companion = File {
        name: "calculation_xtb.hess".into(),
        text: "new Hessian".into(),
    };
    let link = directory.path().join(&companion.name);
    std::os::unix::fs::symlink(directory.path().join("missing.hess"), &link).unwrap();
    let error = export_input::write_files(&output, "new input", &[companion]).unwrap_err();
    assert_eq!(
        error,
        "calculation_xtb.hess already exists; remove it or choose another --out name."
    );
    assert!(!output.exists());
    assert!(std::fs::symlink_metadata(link).unwrap().is_symlink());
}

#[tokio::test]
async fn export_input_applies_custom_settings() {
    let directory = tempfile::tempdir().unwrap();
    let input = directory.path().join("water.xyz");
    std::fs::write(&input, WATER_XYZ).unwrap();
    let (code, out, err) = call(&[
        "export-input",
        input.to_str().unwrap(),
        "--program",
        "orca",
        "--job",
        "single-point",
        "--method",
        "HF",
        "--basis",
        "6-31G(d)",
        "--charge",
        "1",
        "--multiplicity",
        "2",
        "--cores",
        "4",
        "--memory-gb",
        "4",
        "--title",
        "ion",
        "--extra",
        "TightSCF",
    ])
    .await;
    assert_eq!(code, SUCCESS);
    assert_eq!(
        err,
        "warning: Open shell: check ⟨S²⟩ and consider an SCF stability check.\nwarning: ORCA gets only 768 MB per core; raise Memory or lower Cores.\n"
    );
    for expected in [
        "# ion\n",
        "! UHF HF 6-31G(d) SP TightSCF\n",
        "%pal nprocs 4 end\n",
        "%maxcore 768\n",
        "* xyz 1 2\n",
    ] {
        assert!(out.contains(expected), "missing {expected:?}: {out}");
    }
}

#[tokio::test]
async fn export_input_refinement_flags_change_only_the_second_level() {
    let directory = tempfile::tempdir().unwrap();
    let input = directory.path().join("water.xyz");
    std::fs::write(&input, WATER_XYZ).unwrap();
    for (program, method, basis) in [
        ("gaussian", "#p B3LYP/Def2SVP", "#p HF/Def2TZVP"),
        ("orca", "! r2SCAN-3c TightOpt Freq", "! HF def2-TZVP SP"),
    ] {
        let (code, out, err) = call(&[
            "export-input",
            input.to_str().unwrap(),
            "--program",
            program,
            "--job",
            "two-level",
            "--refinement-method",
            "HF",
            "--refinement-basis",
            "def2-TZVP",
        ])
        .await;
        assert_eq!(code, SUCCESS, "{err}");
        assert!(
            out.find(method).unwrap() < out.find(basis).unwrap(),
            "{out}"
        );
        assert!(!out.contains("RIJCOSX"));
        assert!(err.contains("G = E(high) + (G − E)(low)."));
    }
    let (code, _, err) = call(&[
        "export-input",
        input.to_str().unwrap(),
        "--program",
        "orca",
        "--job",
        "single-point",
        "--refinement-basis",
        "def2-TZVP",
    ])
    .await;
    assert_ne!(code, SUCCESS);
    assert!(err.contains("require --job two-level"));
}

#[tokio::test]
async fn export_input_uses_a_gamess_basis_when_omitted() {
    let directory = tempfile::tempdir().unwrap();
    let input = directory.path().join("water.xyz");
    let output = directory.path().join("chosen.inp");
    std::fs::write(&input, WATER_XYZ).unwrap();
    let args = [
        "export-input",
        input.to_str().unwrap(),
        "--program",
        "gamess",
    ];

    let (code, out, err) = call(&args).await;
    assert_eq!(code, SUCCESS, "{err}");
    assert!(out.contains(" $BASIS GBASIS=CCT $END\n"));

    let explicit_path = [args.as_slice(), &["--out", output.to_str().unwrap()]].concat();
    let (code, stdout, err) = call(&explicit_path).await;
    assert_eq!((code, stdout.as_str()), (SUCCESS, ""), "{err}");
    assert_eq!(std::fs::read_to_string(output).unwrap(), out);

    let valid_basis = [args.as_slice(), &["--method", "HF", "--basis", "STO-3G"]].concat();
    let (code, out, err) = call(&valid_basis).await;
    assert_eq!(code, SUCCESS, "{err}");
    assert!(out.contains(" $BASIS GBASIS=STO NGAUSS=3 $END\n"));

    for basis in ["def2-SVP", ""] {
        let invalid_basis = [args.as_slice(), &["--method", "HF", "--basis", basis]].concat();
        let (code, out, err) = call(&invalid_basis).await;
        assert_eq!((code, out.as_str()), (FAILURE, ""), "{basis:?}");
        assert_eq!(err, "reshiki: error: GAMESS: choose a built-in basis.\n");
    }
}

#[tokio::test]
async fn export_input_supports_all_programs_and_warns_on_stderr() {
    let directory = tempfile::tempdir().unwrap();
    let input = directory.path().join("water.xyz");
    std::fs::write(&input, WATER_XYZ).unwrap();
    for (program, template, expected, warning) in [
        ("orca", "2", "! r2SCAN-3c TightOpt Freq TightSCF\n", ""),
        (
            "gamess",
            "3",
            " $BASIS GBASIS=N31 NGAUSS=6 NDFUNC=1 $END\n",
            "warning: GAMESS takes the number of cores when you start it (rungms), not from the file.\n",
        ),
        ("xyz", "1", "3\nwater\n", ""),
    ] {
        let (code, out, err) = call(&[
            "export-input",
            input.to_str().unwrap(),
            "--program",
            program,
            "--template",
            template,
        ])
        .await;
        assert_eq!(code, SUCCESS, "{program}: {err}");
        assert_eq!(err, warning, "{program}");
        assert!(out.contains(expected), "{program}: {out}");
    }
    let (code, _, err) = call(&[
        "export-input",
        input.to_str().unwrap(),
        "--program",
        "gamess",
        "--method",
        "MP2",
        "--basis",
        "6-31G(d)",
    ])
    .await;
    assert_eq!(code, SUCCESS);
    assert_eq!(
        err,
        concat!(
            "warning: GAMESS takes the number of cores when you start it (rungms), not from the file.\n",
            "warning: Parallel GAMESS MP2 needs MEMDDI: add a line such as  $SYSTEM MEMDDI=100 $END under Extra keywords.\n",
        )
    );
    let (code, out, err) = call(&[
        "export-input",
        input.to_str().unwrap(),
        "--program",
        "orca",
        "--job",
        "transition-state",
    ])
    .await;
    assert_eq!(code, SUCCESS, "{err}");
    assert!(out.contains("%geom\n  Calc_Hess true\nend\n"), "{out}");
    assert_eq!(
        err,
        "warning: No xTB Hessian: ORCA computes the first Hessian itself.\n"
    );
    let (code, _, err) = call(&[
        "export-input",
        input.to_str().unwrap(),
        "--program",
        "gaussian",
        "--charge",
        "1",
    ])
    .await;
    assert_eq!(code, FAILURE, "{err}");
    assert_eq!(
        err,
        "reshiki: error: Charge 1 and multiplicity 1 do not fit 9 electrons.\n"
    );
}

#[tokio::test]
async fn export_input_reports_writer_errors_and_ignores_xyz_settings() {
    let directory = tempfile::tempdir().unwrap();
    let input = directory.path().join("water.xyz");
    std::fs::write(&input, WATER_XYZ).unwrap();
    for (options, message) in [
        (
            &["--multiplicity", "0"][..],
            "Multiplicity must be at least 1.",
        ),
        (&["--cores", "0"], "Cores and memory must be at least 1."),
        (&["--method", "", "--basis", ""], "Enter a method."),
    ] {
        let tokens = [
            &[
                "export-input",
                input.to_str().unwrap(),
                "--program",
                "gaussian",
            ][..],
            options,
        ]
        .concat();
        let (code, out, err) = call(&tokens).await;
        assert_eq!(code, FAILURE, "{tokens:?}: {err}");
        assert!(out.is_empty());
        assert_eq!(err, format!("reshiki: error: {message}\n"));
    }
    let (code, out, err) = call(&[
        "export-input",
        input.to_str().unwrap(),
        "--program",
        "xyz",
        "--cores",
        "0",
        "--memory-gb",
        "0",
        "--multiplicity",
        "0",
        "--method",
        "",
        "--basis",
        "",
    ])
    .await;
    assert_eq!((code, err.as_str()), (SUCCESS, ""));
    assert!(out.starts_with("3\nwater\n"));
}

#[tokio::test]
async fn export_input_reports_invalid_xyz_and_missing_files() {
    let directory = tempfile::tempdir().unwrap();
    let input = directory.path().join("invalid.xyz");
    for (text, message) in [
        (
            "invalid\n",
            "The XYZ input needs an atom count on the first line.",
        ),
        ("1\n", "The XYZ input needs a comment line."),
        (
            "1\nProperties=species:S:1:charge:R:1\nH 0.2 0 0 0.74\n",
            "XYZ Properties needs species:S:1 and pos:R:3 columns.",
        ),
        (
            "1\ncomment\n",
            "Invalid XYZ atom 1: expected an element and finite x y z coordinates.",
        ),
        (
            "1\ncomment\nUnknown 0 0 0\n",
            "Invalid XYZ atom 1: expected an element and finite x y z coordinates.",
        ),
        (
            "1\ncomment\nH NaN 0 0\n",
            "Invalid XYZ atom 1: expected an element and finite x y z coordinates.",
        ),
        ("0\ncomment\n", "The structure has no atoms."),
    ] {
        std::fs::write(&input, text).unwrap();
        let (code, out, err) =
            call(&["export-input", input.to_str().unwrap(), "--program", "xyz"]).await;
        assert_eq!(code, FAILURE, "{text:?}: {err}");
        assert!(out.is_empty());
        assert_eq!(err, format!("reshiki: error: {message}\n"));
    }
    let (code, out, err) = call(&[
        "export-input",
        directory.path().join("missing.xyz").to_str().unwrap(),
        "--program",
        "gaussian",
    ])
    .await;
    assert_eq!(code, FAILURE);
    assert!(out.is_empty());
    assert!(err.starts_with("reshiki: error: cannot read "), "{err}");
}

#[test]
fn path_orbitals_parses_its_outputs_and_views() {
    use super::args::PathOrbitals;
    use crate::path_orbitals::report::View;
    assert_eq!(
        parsed(&["path-orbitals", "--from", "da"]),
        Ok(Command::PathOrbitals(PathOrbitals {
            from: "da".into(),
            result: None,
            place_arrows: None,
            json: None,
            svg: None,
            png: None,
            view: None,
            light: false,
            coefficients: false,
        })),
    );
    assert_eq!(
        parsed(&[
            "path-orbitals",
            "--from",
            "da.rsk",
            "--result",
            "0",
            "--place-arrows",
            "arrows.rsk",
            "--json",
            "o.json",
            "--svg",
            "o.svg",
            "--png",
            "o.png",
            "--diagram",
            "symmetry",
            "--light",
            "--coefficients",
        ]),
        Ok(Command::PathOrbitals(PathOrbitals {
            from: "da.rsk".into(),
            result: Some(0),
            place_arrows: Some("arrows.rsk".into()),
            json: Some("o.json".into()),
            svg: Some("o.svg".into()),
            png: Some("o.png".into()),
            view: Some(View::Symmetry),
            light: true,
            coefficients: true,
        })),
    );
    for (tokens, error) in [
        (
            &["path-orbitals"][..],
            "path-orbitals needs --from DIR or FILE.rsk",
        ),
        (
            &["path-orbitals", "--from", "da", "--png", "-"],
            "--png needs a file or directory path",
        ),
        (
            &["path-orbitals", "--from", "da", "--diagram", "mo"],
            "--diagram must be energy, symmetry or wh",
        ),
        (
            &["path-orbitals", "--from", "da", "--alpb", "water"],
            "unknown option `--alpb`",
        ),
        (
            &["path-orbitals", "da"],
            "path-orbitals takes no positional input; use --from DIR or FILE.rsk",
        ),
    ] {
        assert_eq!(parsed(tokens), Err(error.into()), "{tokens:?}");
    }
}

#[cfg(feature = "xtb")]
#[tokio::test(flavor = "multi_thread")]
async fn path_orbitals_refuses_one_file_for_json_and_svg_before_any_work() {
    let dir = tempfile::tempdir().unwrap();
    let from = dir.path().to_str().unwrap();
    let json = dir.path().join("café");
    // The same file through `.`; through case or Unicode normalization only where
    // the file system folds them, as APFS does and ext4 does not.
    for svg in ["./café", "CAFÉ", "cafe\u{301}"].map(|name| dir.path().join(name)) {
        std::fs::write(&json, "").unwrap();
        let alias = svg.exists();
        std::fs::remove_file(&json).unwrap();
        let (code, out, err) = call(&[
            "path-orbitals",
            "--from",
            from,
            "--json",
            json.to_str().unwrap(),
            "--svg",
            svg.to_str().unwrap(),
        ])
        .await;
        assert_eq!(code, FAILURE);
        assert!(out.is_empty());
        // An alias is refused before reading the (missing) source, so before the worker.
        let error = if alias {
            format!("--json and --svg both name {}", svg.display())
        } else {
            format!(
                "{from} has no irc-path.json; rerun `reshiki --cli ts --out-dir` with this version"
            )
        };
        assert_eq!(err, format!("reshiki: error: {error}\n"), "{svg:?}");
        // A failed run removes the outputs it created.
        assert!(!json.exists() && !svg.exists(), "{svg:?}");
    }
    // An output that exists may be one an interrupted run created.
    std::fs::write(&json, "").unwrap();
    let (code, _, err) = call(&[
        "path-orbitals",
        "--from",
        from,
        "--json",
        json.to_str().unwrap(),
    ])
    .await;
    assert_eq!(code, FAILURE);
    assert_eq!(
        err,
        format!(
            "reshiki: error: {} already exists; if it is an empty file left by an interrupted run, delete it\n",
            json.display()
        )
    );
}

#[cfg(feature = "xtb")]
#[tokio::test(flavor = "multi_thread")]
async fn path_orbitals_needs_the_ts_irc_path() {
    let dir = tempfile::tempdir().unwrap();
    let from = dir.path().to_str().unwrap();
    let (code, out, err) = call(&["path-orbitals", "--from", from]).await;
    assert_eq!(code, FAILURE);
    assert!(out.is_empty());
    assert_eq!(
        err,
        format!(
            "reshiki: error: {from} has no irc-path.json; rerun `reshiki --cli ts --out-dir` with this version\n"
        )
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn smarts_conversion_preserves_query_text_and_refuses_molecular_output() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("ring.smarts");
    std::fs::write(&path, "[#6;R](=[#8])\n").unwrap();
    let file = path.to_str().unwrap();
    let (code, out, err) = call(&[
        "convert",
        file,
        "--from",
        "smarts",
        "--to",
        "svg",
        "--svg-text",
        "live",
    ])
    .await;
    assert_eq!(code, SUCCESS, "{err}");
    assert!(out.contains("[#6;R]") && out.contains("[#8]"), "{out}");
    let (code, out, err) = call(&["convert", file, "--to", "smarts"]).await;
    assert_eq!(code, SUCCESS, "{err}");
    assert_eq!(out.trim(), "[#6;R]=[#8]");
    let (code, out, err) = call(&["convert", file, "--to", "smiles"]).await;
    assert_ne!(code, SUCCESS);
    assert!(out.is_empty() && err.contains("SMARTS"), "{err}");
    let (code, out, err) = call(&["convert", "--smiles", "CC(=O)C", "--to", "smarts"]).await;
    assert_eq!(code, SUCCESS, "{err}");
    assert_eq!(crate::smarts::read(&out).unwrap().atoms.len(), 4);
}

mod pictures;
mod reactions;
