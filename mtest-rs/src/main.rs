//! `mtest-rs`: tests an MFront behaviour at one material point, reading the
//! same `.mtest` files as MTest and writing the same `.res` files.
//!
//! An unofficial, independent reimplementation in Rust of a subset of MTest,
//! which is part of TFEL, built on rustfront. Not affiliated with the TFEL
//! project, CEA or EDF.
//!
//! ```text
//! mtest-rs [options] <file.mtest>… [--output <file.res>]
//! ```
//!
//! The options are MTest's: `--verbose[=level]`, `--result-file-output[=bool]`,
//! `--xml-output[=bool]`, `--@name@=value` (replaces `@name@` in the file),
//! `--@Keyword=value` (the command `@Keyword value;` before the file), and
//! `--rounding-direction-mode=ToNearest`, the default mode, the only one.

mod expression;
mod finite_strain;
mod input;
mod simulation;

use std::path::Path;
use std::process::ExitCode;
use std::time::Instant;

use rustfront::{Behaviour, Hypothesis, MaterialProperty, OutOfBoundsPolicy, Settings};

fn main() -> ExitCode {
    let mut files = Vec::new();
    let mut output = None;
    let mut quiet = false;
    let mut result_file_output = true;
    let mut xml_output = false;
    let mut substitutions = Vec::new();
    let mut commands = String::new();
    let mut arguments = std::env::args().skip(1);
    while let Some(argument) = arguments.next() {
        let (name, value) = match argument.split_once('=') {
            Some((name, value)) => (name, Some(value)),
            None => (argument.as_str(), None),
        };
        let known = match name {
            "--output" => arguments.next().map(|o| output = Some(o)),
            "--verbose" => {
                let levels = [
                    "quiet", "level0", "level1", "level2", "level3", "debug", "full",
                ];
                value
                    .is_none_or(|v| levels.contains(&v))
                    .then(|| quiet = matches!(value, Some("quiet" | "level0")))
            }
            // Alone, or followed by `=true` or `=false`.
            "--result-file-output" | "--xml-output" => match value {
                None | Some("true") => Some(true),
                Some("false") => Some(false),
                Some(_) => None,
            }
            .map(|f| {
                if name == "--xml-output" {
                    xml_output = f;
                } else {
                    result_file_output = f;
                }
            }),
            "--rounding-direction-mode" => (value == Some("ToNearest")).then_some(()),
            // A substitution, which MTest makes in the whole file.
            _ if name.len() > 3 && name.starts_with("--@") && name.ends_with('@') => {
                value.map(|v| substitutions.push((name[2..].to_owned(), v.to_owned())))
            }
            // A command, read before the file.
            _ if name.starts_with("--@") => {
                commands += &format!("{} {};", &name[2..], value.unwrap_or_default());
                Some(())
            }
            _ if name.starts_with('-') => None,
            _ => {
                files.push(argument.clone());
                Some(())
            }
        };
        if known.is_none() {
            eprintln!(
                "mtest-rs: unknown option or value `{argument}`\n\
                 usage: mtest-rs [--verbose[=level]] [--result-file-output[=bool]] \
                 [--xml-output[=bool]] [--@name@=value] [--@Keyword=value] \
                 [--rounding-direction-mode=ToNearest] <file.mtest>… [--output <file.res>]"
            );
            return ExitCode::from(2);
        }
    }
    if files.is_empty() || (output.is_some() && files.len() > 1) {
        eprintln!("usage: mtest-rs [options] <file.mtest>… [--output <file.res>, one file only]");
        return ExitCode::from(2);
    }

    let mut success = true;
    for file in &files {
        // Like MTest, `<name>.res` and `<name>.xml` in the current directory
        // by default.
        let stem = Path::new(file)
            .file_stem()
            .map_or("mtest", |s| s.to_str().unwrap_or("mtest"));
        // Reading the file and loading the libraries: no report when they
        // fail, as in MTest.
        let loaded = (|| -> Result<_, String> {
            let mut source =
                std::fs::read_to_string(file).map_err(|e| format!("cannot read `{file}`: {e}"))?;
            for (pattern, value) in &substitutions {
                source = source.replace(pattern, value);
            }
            // On the first line, so that the lines of the file keep their
            // numbers.
            let test =
                input::parse(&(commands.clone() + &source)).map_err(|e| format!("{file}: {e}"))?;
            let parameters: Vec<_> = test
                .parameters
                .iter()
                .map(|(n, v)| (n.as_str(), *v))
                .collect();
            let settings = Settings {
                parameters: &parameters,
                out_of_bounds_policy: test.out_of_bounds_policy,
                stress_measure: test.stress_measure,
                finite_strain_tangent_operator: test.finite_strain_tangent_operator,
            };
            // SAFETY: like MTest, mtest-rs loads the library the file names,
            // which must have been generated by MFront; nothing else runs
            // meanwhile. A wrapped behaviour is loaded in 3D.
            let hypothesis = if test.tridimensional_wrapper {
                Hypothesis::Tridimensional
            } else {
                test.hypothesis
            };
            let behaviour =
                unsafe { Behaviour::load(&test.library, &test.behaviour, hypothesis, &settings) }
                    .map_err(|e| e.to_string())?;
            let mut laws = Vec::new();
            for (name, library, law) in &test.material_property_laws {
                // SAFETY: as for the behaviour.
                let property =
                    unsafe { MaterialProperty::load(library, law, &[], OutOfBoundsPolicy::None) }
                        .map_err(|e| e.to_string())?;
                laws.push((name.clone(), property));
            }
            Ok((test, behaviour, laws))
        })();
        let (test, behaviour, laws) = match loaded {
            Ok(loaded) => loaded,
            Err(e) => {
                eprintln!("mtest-rs: {e}");
                success = false;
                continue;
            }
        };

        let start = Instant::now();
        let outcome = simulation::run(&test, &behaviour, &laws, quiet);
        let duration = start.elapsed().as_secs_f64();
        // The report, as MTest's: one line per check, and under a failed
        // one, a line per failure; or the error that stopped the test.
        let mut report = Vec::new();
        let passed = match &outcome {
            Ok(results) => {
                for check in &results.checks {
                    match check {
                        Ok(message) => report.push(format!("SUCCESS : {message}")),
                        Err(failures) => {
                            report.push("FAILURE : ".to_owned());
                            report.extend(failures.iter().map(|f| format!("FAILURE : {f}")));
                        }
                    }
                }
                results.checks.iter().all(Result::is_ok)
            }
            Err(e) => {
                report.push(format!(
                    "test 'unit behaviour test' has thrown an exception ({e})"
                ));
                false
            }
        };
        success &= passed;
        // The results, written even when a check fails, as MTest.
        if let Ok(results) = &outcome {
            let mut text = String::from("# first column: time\n");
            for (i, column) in results.columns.iter().enumerate() {
                text += &format!("# {} column: {column}\n", i + 2);
            }
            let digits = test.output_precision - 1;
            for row in &results.rows {
                let values: Vec<String> = row.iter().map(|v| format!("{v:.digits$e}")).collect();
                text += &values.join(" ");
                text.push('\n');
            }
            let path = output
                .clone()
                .or(test.output_file.clone())
                .or_else(|| result_file_output.then(|| format!("{stem}.res")));
            if let Some(path) = path {
                if let Err(e) = std::fs::write(&path, text) {
                    eprintln!("mtest-rs: cannot write `{path}`: {e}");
                    success = false;
                } else if !quiet {
                    println!("results written to `{path}`");
                }
            }
        }
        // MTest's JUnit report, its special characters escaped.
        if xml_output {
            let escape = |s: &str| {
                s.replace('&', "&amp;")
                    .replace('<', "&lt;")
                    .replace('>', "&gt;")
                    .replace('"', "&quot;")
                    .replace('\'', "&apos;")
            };
            let name = test
                .xml_output_file
                .clone()
                .unwrap_or_else(|| stem.to_owned());
            let path = format!("{}.xml", name.strip_suffix(".xml").unwrap_or(&name));
            let status = if passed { "success" } else { "failure" };
            let mut xml = format!(
                "<?xml version=\"1.0\" ?>\n\
                 <testsuite name=\"{}\">\n\
                 <testcase classname=\"MTest\" name=\"unit behaviour test\" time=\"{duration}\">\n\
                 <{status}>\n",
                escape(&format!("MTest/{stem}"))
            );
            for line in &report {
                xml += &escape(line);
                xml.push('\n');
            }
            xml += &format!("</{status}>\n</testcase>\n</testsuite>\n");
            if let Err(e) = std::fs::write(&path, xml) {
                eprintln!("mtest-rs: cannot write `{path}`: {e}");
                success = false;
            }
        }
        println!(
            "test `MTest/{stem}`: {}",
            if passed { "SUCCESS" } else { "FAILURE" }
        );
        for line in &report {
            println!("{line}");
        }
        match &outcome {
            Err(e) => eprintln!("mtest-rs: {e}"),
            Ok(results) if !passed => {
                let failed = results.checks.iter().filter(|c| c.is_err()).count();
                eprintln!(
                    "mtest-rs: {file}: {failed} of the {} checks of `@Test` failed",
                    results.checks.len()
                );
            }
            Ok(_) => {}
        }
    }
    if success {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
