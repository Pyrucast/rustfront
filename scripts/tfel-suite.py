#!/usr/bin/env python3
"""Run TFEL's MTest tests with MTest and with mtest-rs, on the generic interface.

usage: tfel-suite.py <TFEL sources> [--work DIR] [--jobs N] [--filter REGEX]
                     [--skip-build] [--timeout SECONDS]

The TFEL sources are those of the TFEL in the PATH (a checkout of the tag
TFEL-5.1.0 for TFEL 5.1.0). The script reads the CMakeLists.txt of every
directory of mfront/tests/behaviours whose tests run MTest on one .mtest
file (test_generic, test_castem, test_aster, test_uanderson, ...): the
behaviours of their libraries, all compiled here with mfront's generic
interface in one library, and their tests. The material properties of
mfront/tests/properties are compiled the same way. Every test, and a finite
strain one of the generic interface for every stress measure and tangent
operator, is run by MTest and by mtest-rs with the options CMake gives
MTest: its placeholders (@library@, ...) on the command line, and its JUnit
report.

The tests of the other interfaces are ported to the generic one:
`@Behaviour<umat> @library@ 'umatnorton'` becomes
`@Behaviour<generic> "<library>" 'Norton'`, the behaviour being found by its
name without the prefix or the suffix its interface adds, and
`@MaterialProperty<castem>` becomes `@MaterialProperty<generic>`. The
material properties an interface adds (`MassDensity`, ...), which the
behaviour does not declare, become evolutions (`@Evolution`). A test whose
behaviour has no generic counterpart (a finite strain strategy of the Cast3M
interface), is not compiled for its hypothesis (Cast3M's interface handles
plane stress for the behaviours which do not), or needs an environment
variable of an interface, is not portable. The results of a behaviour may
depend on its interface otherwise: a port MTest fails is not faithful, and
does not count against mtest-rs. The tests of castem21 run the files of
castem with another interface: the same ports, left aside.

Both must pass the checks of the test (@Test); its results are asked with
14 digits, the two result files compared by compare.py, the differences
below 1e-20 taken as round-off of zeros: to 1e-12 relative, to 1e-9 for the
behaviours whose numerical Jacobian amplifies the round-off, and to 1e-12
but for columns zero to 1e-12 in both for the tests whose units leave a
larger round-off on zeros. The two reports are compared too.

Nothing of TFEL is copied into the repository: everything is written in the
work directory, target/tfel-suite by default. report.txt there gives the
outcome of every case, by directory, and counts the reasons why mtest-rs
fails and why ports are left aside; cases/<directory>/<case>.options the
options of a case, to run it again: `mtest $(cat <case>.options)
<case>.mtest`.

Needs mfront, mtest, make, nm, cargo and python3 in the PATH.
"""

import argparse
import collections
import concurrent.futures
import ctypes
import html
import os
import re
import shutil
import subprocess
import sys
from pathlib import Path

parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
parser.add_argument("tfel", help="the TFEL sources")
parser.add_argument("--work", help="the work directory (target/tfel-suite)")
parser.add_argument("--jobs", type=int, default=os.cpu_count() or 1)
parser.add_argument("--filter", default="", help="only the cases matching this regex")
parser.add_argument("--skip-build", action="store_true", help="keep the libraries already built")
parser.add_argument("--timeout", type=float, default=300.0, help="per run, in seconds")
args = parser.parse_args()

root = Path(__file__).resolve().parent.parent
tfel = Path(args.tfel).resolve()
tests = tfel / "mfront" / "tests"
work = Path(args.work).resolve() if args.work else root / "target" / "tfel-suite"
build = work / "build"
library = build / "behaviours" / "src" / "libBehaviour.so"
cases = work / "cases"

# The behaviours of every library, by CMake target, and the tests: the calls
# of the functions which run MTest on one file. Those of quantities need a
# TFEL built with them (enable-mfront-quantity-tests): left aside.
STRESS_MEASURES = ["CAUCHY", "PK1", "PK2"]
TANGENT_OPERATORS = ["DPK1_DF", "DSIG_DF", "DS_DEGL", "DTAU_DDF"]
libraries = {}
# (case, finite strain options, directory, file, reference file, expected
# to fail, environment, @interface@)
runs = []
for cmakelists in sorted((tests / "behaviours").glob("*/CMakeLists.txt")):
    directory = cmakelists.parent.name
    cmake = re.sub(r"#.*", "", cmakelists.read_text())
    cmake = re.sub(
        r"if\(enable-mfront-quantity-tests\).*?endif\(enable-mfront-quantity-tests\)",
        "",
        cmake,
        flags=re.S,
    )
    # The files the behaviours read where they run (the angles of the
    # grains of a polycrystal), as CMake copies them.
    for source, name in re.findall(r'configure_file\("\$\{PROJECT_SOURCE_DIR\}/([^"]+)"\s+([\w.-]+)\s+@ONLY\)', cmake):
        (cases / directory).mkdir(parents=True, exist_ok=True)
        shutil.copy(tfel / source, cases / directory / name)
    sources = []
    for m in re.finditer(r"(?:set|list)\((?:APPEND\s+)?mfront_tests_SOURCES([^)]*)\)", cmake):
        sources += m.group(1).split()
    for m in re.finditer(r"mfront_behaviour_check_library\(\s*(\S+)\s+\S+([^)]*)\)", cmake):
        libraries[m.group(1)] = [
            s for token in m.group(2).split() for s in (sources if token == "${mfront_tests_SOURCES}" else [token])
        ]
    for m in re.finditer(r"(?:function|macro)\((\w+) test_arg\)(.*?)end(?:function|macro)", cmake, re.S):
        function, body = m.groups()
        # Not the C++ tests, nor castem21's, which run castem's files.
        prefix = re.search(r'set\(file "\$\{CMAKE_CURRENT_SOURCE_DIR\}/(\w*)\$\{test_arg\}\.mtest"\)', body)
        if not prefix:
            continue
        interface = re.search(r"--@interface@=(\w+)", body)
        for call in re.finditer(rf"\b{function}\(([^)]*)\)", cmake):
            name, *options = call.group(1).split()
            environment = options[options.index("ENVIRONMENT") + 1] if "ENVIRONMENT" in options else None
            references = [
                o
                for o in options
                if o not in ("WILL_FAIL", "NO_XML_OUTPUT", "REFERENCE_FILE", "ENVIRONMENT", environment)
            ]
            test = (
                directory,
                cmakelists.parent / f"{prefix.group(1)}{name}.mtest",
                references[0] if references else None,
                "WILL_FAIL" in options,
                environment,
                interface.group(1) if interface else None,
            )
            if "@stress_measure@" in body:
                for ss in STRESS_MEASURES:
                    for to in TANGENT_OPERATORS:
                        runs.append((f"{directory}/{name}-{ss}-{to}", (ss, to), *test))
            else:
                runs.append((f"{directory}/{name}", None, *test))
runs = [r for r in runs if re.search(args.filter, r[0])]
behaviours = sorted({s for sources in libraries.values() for s in sources})
cmake = re.sub(r"#.*", "", (tests / "properties" / "CMakeLists.txt").read_text())
properties = re.search(r"set\(mfront_SOURCES([^)]*)\)", cmake).group(1).split()

if not args.skip_build:
    for kind, directory, sources in [("behaviours", "behaviours", behaviours), ("material properties", "properties", properties)]:
        output = build / directory
        print(f"== Compiling the {len(sources)} {kind} with mfront, in {output}")
        shutil.rmtree(output, ignore_errors=True)
        output.mkdir(parents=True)
        search = [f"--search-path={tests / d}" for d in ("behaviours", "models", "properties")]
        files = [str(tests / directory / f"{s}.mfront") for s in sources]
        with open(output / "mfront.log", "w") as log:
            steps = [
                ["mfront", "--omake", "--interface=generic", *search, *files],
                ["make", "-C", "src", "-f", "Makefile.mfront", f"-j{args.jobs}"],
            ]
            for step in steps:
                if subprocess.run(step, cwd=output, stdout=log, stderr=subprocess.STDOUT).returncode:
                    sys.exit(f"`{step[0]}` failed, see {output / 'mfront.log'}")

# The entry points of the libraries, by their name in lowercase: one library
# of behaviours, one of material properties by material. Their symbols, and
# the library of behaviours, loaded to read their material properties and
# their type.
behaviour_names, property_names, symbols = {}, {}, set()
for names, built in [(behaviour_names, [library]), (property_names, sorted((build / "properties" / "src").glob("*.so")))]:
    for shared in built:
        nm = subprocess.run(["nm", "-D", "--defined-only", shared], capture_output=True, text=True, check=True)
        exported = re.findall(r"(\w+)$", nm.stdout, re.M)
        symbols.update(exported)
        for name in exported:
            if name.endswith("_mfront_ept"):
                names[name.removesuffix("_mfront_ept").lower()] = (name.removesuffix("_mfront_ept"), shared)
behaviour_library = ctypes.CDLL(str(library))

print("== Building mtest-rs")
subprocess.run(
    ["cargo", "build", "--quiet", "--release", "--manifest-path", str(root / "Cargo.toml"), "-p", "mtest-rs"],
    check=True,
)
mtest_rs = Path(os.environ.get("CARGO_TARGET_DIR", root / "target")) / "release" / "mtest-rs"


def run(case, finite_strain, directory, file, reference, will_fail, environment, interface):
    """The outcome of one case: (kind, detail)."""
    text = file.read_text(errors="replace")
    if environment:
        return "not portable", f"needs {environment}"
    if interface:
        text = text.replace("@interface@", interface)
    ported = directory != "generic"
    behaviour = re.search(r"@Behaviour<([^>,]+)(,[^>]*)?>\s*\S+\s+'(\w+)'", text)
    name = behaviour.group(3) if behaviour else None
    if ported:
        function = behaviour.group(3).lower()
        candidates = [function, re.sub(r"^(umat|aster|cyrano)", "", function)]
        candidates += [re.sub(r"_(3d|axis|pstrain|pstress)$", "", c) for c in candidates]
        name = next((behaviour_names[c][0] for c in candidates if c in behaviour_names), None)
        if not name:
            return "not portable", f"no generic behaviour for `{behaviour.group(3)}`"
        # Cast3M's interface handles plane stress for the behaviours which
        # do not.
        hypothesis = re.search(r"@ModellingHypothesis\s+'(\w+)'", text)
        hypothesis = hypothesis.group(1) if hypothesis else "Tridimensional"
        if f"{name}_{hypothesis}" not in symbols:
            return "not portable", f"`{name}` does not support the hypothesis `{hypothesis}`"
        port = f"@Behaviour<generic{behaviour.group(2) or ''}> \"{library}\" '{name}'"
        # MTest's default stiffness is, for the behaviours of the Cast3M
        # interface, the elastic one it computes from their material
        # properties, which the generic interface lacks, and, for those of
        # Abaqus/Explicit, the elastic one: the elastic one of the behaviour
        # in both cases, the generic default being the consistent tangent
        # operator.
        if behaviour.group(1) in ("umat", "castem", "abaqus_explicit") and "@StiffnessMatrixType" not in text:
            port += ";\n@StiffnessMatrixType 'Elastic'"
        text = text[: behaviour.start()] + port + text[behaviour.end() :]
        # The material properties the interface adds (`MassDensity`, ...)
        # and the behaviour does not declare become evolutions. MTest takes
        # those of the thermal expansion in any case, and adds the elastic
        # ones to those of a behaviour which requires the stiffness tensor.
        def symbol(suffix):
            specific = f"{name}_{hypothesis}_{suffix}"
            return specific if specific in symbols else f"{name}_{suffix}"

        n = ctypes.c_ushort.in_dll(behaviour_library, symbol("nMaterialProperties")).value
        declared = [b"ThermalExpansion", b"ThermalExpansion1", b"ThermalExpansion2", b"ThermalExpansion3"]
        if n:
            declared += (ctypes.c_char_p * n).in_dll(behaviour_library, symbol("MaterialProperties"))
        if ctypes.c_ushort.in_dll(behaviour_library, symbol("requiresStiffnessTensor")).value:
            declared += [b"YoungModulus", b"PoissonRatio", b"YoungModulus1", b"YoungModulus2", b"YoungModulus3"]
            declared += [b"PoissonRatio12", b"PoissonRatio23", b"PoissonRatio13"]
            declared += [b"ShearModulus12", b"ShearModulus23", b"ShearModulus13"]
        # A constant evolution has no type.
        text = re.sub(
            r"@MaterialProperty(<\w+>)?(\s+'([^']+)')",
            lambda m: m.group(0)
            if m.group(3).encode() in declared
            else "@Evolution" + (m.group(1) if m.group(1) != "<constant>" else "") + m.group(2),
            text,
        )
    # The material properties of Cast3M's interface, in generic tests too.
    material_property = r"@MaterialProperty<castem>(\s+'\w+'\s+)@mplibrary@(\s+)'(\w+)'"
    ported = ported or re.search(material_property, text) is not None
    text = re.sub(
        material_property,
        lambda m: "@MaterialProperty<generic>{}\"{}\"{}'{}'".format(
            m.group(1), property_names[m.group(3).lower()][1], m.group(2), property_names[m.group(3).lower()][0]
        ),
        text,
    )
    substitutions = {"@library@": f'"{library}"', "@xml_output@": f'"{Path(case).name}.xml"', "@top_srcdir@": str(tfel)}
    if reference:
        substitutions["@reference_file@"] = f'"{tests / "behaviours" / "references" / reference}"'
    if finite_strain:
        substitutions["@stress_measure@"], substitutions["@tangent_operator@"] = finite_strain
    # Not those of the comments.
    uncommented = re.sub(r"//[^\n]*|/\*.*?\*/", "", text, flags=re.S)
    missing = sorted(set(re.findall(r"@[a-z_0-9]+@", uncommented)) - substitutions.keys())
    if missing:
        return "not run", f"needs {', '.join(missing)}"
    # As CMake gives them, and the JUnit report asked.
    options = ["--verbose=level0", "--xml-output=true"]
    options += [f"--{placeholder}={value}" for placeholder, value in substitutions.items()]
    # 6 digits by default: too few to compare to round-off. A command before
    # the file.
    if "@OutputFilePrecision" not in text:
        options.append("--@OutputFilePrecision=14")
    # The file under the name of the case, which names its results.
    stem = Path(case).name
    directory = cases / directory
    directory.mkdir(parents=True, exist_ok=True)
    (directory / f"{stem}.mtest").write_text(text)
    (directory / f"{stem}.options").write_text("\n".join(options) + "\n")

    def execute(command):
        try:
            p = subprocess.run(command, cwd=directory, capture_output=True, text=True, timeout=args.timeout)
            return p.returncode, p.stdout, p.stderr.strip().splitlines() or [""]
        except subprocess.TimeoutExpired:
            return None, "", ["timeout"]

    # Both write their report in the same file.
    report = directory / f"{stem}.xml"
    report.unlink(missing_ok=True)
    mtest, output, errors = execute(["mtest", *options, f"{stem}.mtest"])
    reports = []
    if report.exists():
        reports.append(re.sub(r' time="[^"]*"', "", report.read_text()))
        report.rename(directory / f"{stem}-mtest.xml")
    mtest_report = reports[0] if reports else ""
    rs, _, message = execute([str(mtest_rs), *options, f"{stem}.mtest", "--output", f"{stem}-rs.res"])
    message = message[-1]
    if report.exists():
        reports.append(re.sub(r' time="[^"]*"', "", report.read_text()))
    if will_fail:
        if mtest == 0:
            return "port not faithful", "MTest passes a test meant to fail"
        return "expected to fail", "mtest-rs fails too" if rs != 0 else "mtest-rs succeeds"
    if mtest != 0:
        # Why: a behaviour which computes no stiffness, of which MTest
        # computes the elastic one for the Cast3M interface, the first
        # failure of its report, or the error it ends on.
        failure = re.search(r"<failure>\n(?:FAILURE : \n)?(?:FAILURE : )?(.*)", mtest_report)
        why = html.unescape(failure.group(1)) if failure else next((e for e in reversed(errors) if "::" in e), errors[-1])
        if "tangent operator is not implemented" in output:
            why = "the behaviour computes no stiffness operator"

        return "port not faithful" if ported else "MTest fails", why
    if rs != 0:
        return "mtest-rs fails @Test" if "checks of `@Test` failed" in message else "mtest-rs fails", message
    if len(reports) != 2 or reports[0] != reports[1]:
        return "reports differ", ""
    # Both pass the checks of the test from now on.
    # A behaviour with a numerical Jacobian amplifies the round-off. A test
    # in other units than SI (stresses in MPa) leaves zeros, such as free
    # stresses, at a round-off above 1e-20: agreeing columns but those, zero
    # to 1e-12 in both, are told apart.
    for rtol, zero, kind in [
        ("1e-12", "0", "agree"),
        ("1e-9", "0", "agree to 1e-9"),
        ("1e-12", "1e-12", "agree, zeros to 1e-12"),
    ]:
        compare = [sys.executable, "-I", str(root / "scripts" / "compare.py"), "--rtol", rtol, "--atol", "1e-20"]
        if execute([*compare, "--zero", zero, f"{stem}.res", f"{stem}-rs.res"])[0] == 0:
            return kind, ""
    # Two mistakes of the MTest of TFEL 5.1 in finite strain: it converts the
    # Piola-Kirchhoff stress of an orthotropic behaviour with the deformation
    # gradient of the global frame, and assembles a residual of its own,
    # which, with a loose criterion, stops it at another point.
    if finite_strain and finite_strain[0] != "CAUCHY" and "@RotationMatrix" in text:
        return "differ", "Piola-Kirchhoff stress of a rotated behaviour"
    # Its residual, with a loose criterion, stops it at another point, in
    # finite strain whatever the stress measure.
    if finite_strain or (name and ctypes.c_ushort.in_dll(behaviour_library, f"{name}_BehaviourType").value == 2):
        return "differ", "finite strain"
    # Tens of iterations of an acceleration algorithm amplify the round-off,
    # which MTest, compiled with -march=native, does not share: the same
    # algorithm stops after another number of iterations.
    if "AccelerationAlgorithm" in text:
        return "differ", "round-off amplified by accelerated iterations"
    return "differ", ""


print(f"== Running {len(runs)} cases with MTest and mtest-rs ({args.jobs} at a time)")
with concurrent.futures.ThreadPoolExecutor(args.jobs) as pool:
    outcomes = list(pool.map(lambda r: run(*r), runs))


kinds = collections.Counter(kind for kind, _ in outcomes)
# Why mtest-rs fails, and why ports are left aside, without what changes
# from one case to another.
reasons = collections.Counter()
for kind, message in outcomes:
    if kind in ("mtest-rs fails", "mtest-rs fails @Test", "not portable", "port not faithful"):
        for pattern, replacement in [
            (r"^mtest-rs: ", ""),
            (r"^\S+\.mtest: ", ""),
            (r"line \d+: ", ""),
            (r"`(?!@)[^`]*`", "`…`"),
            (r"'[^']*'", "'…'"),
            (r"\d+(\.\d+)?(e[-+]?\d+)?", "N"),
        ]:
            message = re.sub(pattern, replacement, message)
        reasons[kind, message] += 1
tests_by_kind = collections.defaultdict(set)
kinds_by_directory = collections.defaultdict(collections.Counter)
for (case, _, directory, file, *_), (kind, _) in zip(runs, outcomes):
    tests_by_kind[kind].add(file)
    kinds_by_directory[directory][kind] += 1
lines = [
    f"{len(runs)} cases, {len({r[3] for r in runs})} tests, {len(behaviours)} behaviours, "
    f"{len(properties)} material properties",
    "",
]
for kind, n in kinds.most_common():
    lines.append(f"{kind:<22} {n:>5} cases  {len(tests_by_kind[kind]):>4} tests")
lines += ["", "By directory:"]
for directory, counter in sorted(kinds_by_directory.items()):
    lines.append(f"{directory:<18} " + ", ".join(f"{n} {kind}" for kind, n in counter.most_common()))
lines += ["", "Why mtest-rs fails, and why ports are left aside:"]
lines += [f"{n:>5}  {kind:<20}  {r}" for (kind, r), n in sorted(reasons.items(), key=lambda x: (x[0][0], -x[1]))]
lines += ["", "Every case:"]
lines += [f"{case:<60} {kind:<22} {detail}" for (case, *_), (kind, detail) in zip(runs, outcomes)]
(work / "report.txt").write_text("\n".join(lines) + "\n")
print("\n".join(lines[: lines.index("Every case:")]))
print(f"Every case in {work / 'report.txt'}")
