# rustfront

[![CI](https://github.com/Pyrucast/rustfront/actions/workflows/ci.yml/badge.svg)](https://github.com/Pyrucast/rustfront/actions/workflows/ci.yml)
[![crates.io](https://img.shields.io/crates/v/rustfront.svg)](https://crates.io/crates/rustfront)
[![docs.rs](https://docs.rs/rustfront/badge.svg)](https://docs.rs/rustfront)

Evaluate [MFront] material behaviours (constitutive laws) at a material point,
in pure Rust. This repository holds two crates, released together under one
version:

- [`rustfront`](rustfront), the library: it loads the libraries generated with
  MFront's `generic` interface and integrates a behaviour at one material
  point, with no [MGIS] and no C or C++ build dependency. Its
  [README](rustfront/README.md) presents the API through a minimal example.
- [`mtest-rs`](mtest-rs), the command line tool: an unofficial, independent
  reimplementation of a subset of MTest built on `rustfront`, which reads the
  same `.mtest` files and writes the same `.res` files.

## Development

The tests compile the behaviours of `rustfront/tests/behaviours` with `mfront`
and fail without it; the comparison with MTest needs `mtest`. Both come with
TFEL 5.1.0 or later:

```bash
./scripts/check.sh                            # every check of the CI
./scripts/install-tfel.sh <version> <prefix>  # builds and installs a TFEL version
```

## Try it

With `mfront`, `mtest` and `tfel-config` (TFEL 5.1.0 or later), `cargo` and
`python3` in the `PATH`:

```bash
./scripts/try.sh
```

The script compiles the test behaviours of `rustfront/tests/behaviours`,
runs the minimal example, then runs every case of `mtest-rs/cases` with
MTest and with mtest-rs, compares the two result files column by column
with `scripts/compare.py`, and their JUnit reports, checks that both make
the same number of Newton iterations at every step, and that both fail alike
on a check of `@Test` made wrong on purpose. Everything it writes goes to
`target/try`.

The MTest of TFEL 5.1 and before has two mistakes in finite strain, fixed in
TFEL's master branch, which mtest-rs follows (see `mtest-rs/README.md`): with
such an MTest, the finite strain cases agree in results, not in iterations,
and the two cases it gets wrong are compared with its results on the same
tests written otherwise.

`scripts/tfel-suite.py <TFEL sources>` goes further: it compiles the test
behaviours of TFEL's generic interface from a checkout of the TFEL sources
(the version of the TFEL in the `PATH`), runs each of their MTest tests with
MTest and with mtest-rs, with the options CMake gives MTest, and reports
which ones agree, and why mtest-rs fails on the others. Everything it writes
goes to `target/tfel-suite`.

With TFEL 5.1.0, `rustfront` loads the 154 behaviours. The 230 tests make
1209 cases, each finite strain test being run with the 12 combinations of a
stress measure and a tangent operator, and mtest-rs runs all of them. On
every case MTest runs, mtest-rs passes the checks of the test (`@Test`), as
MTest does, and writes the same JUnit report; their results compare so:

| Outcome                                                                       | Cases |
|-------------------------------------------------------------------------------|------:|
| mtest-rs and MTest agree to 1e-12                                             |  1065 |
| agree to 1e-9: round-off amplified by a numerical Jacobian or by acceleration |    43 |
| agree to 1e-12, but for zeros of round-off: free stresses of a test in MPa    |     1 |
| both fail, as the test expects                                                |    10 |
| differ: the two finite strain mistakes of MTest 5.1                           |    88 |
| differ: round-off amplified by 37 to 45 accelerated iterations per step       |     1 |
| MTest crashes                                                                 |     1 |

MTest is compiled with `-march=native`, so its products may be fused:
mtest-rs, which follows its algorithm, cannot follow its round-off bit for
bit. Where a numerical Jacobian or tens of iterations of an acceleration
algorithm amplify it, the results agree to 1e-9 only; in orthotropiccreep,
the accelerated iterations of both agree to six digits for twenty
iterations, then part, and stop after another number of iterations, as
reversing the order of a single sum in mtest-rs does. In ThermoElasticity,
whose stresses are in MPa, the free stresses are zeros of round-off, 4.5e-13
in both, not on the same components.

## Releasing

`rustfront` and `mtest-rs` share one version, declared twice in the root
`Cargo.toml`: in `[workspace.package]`, and in the `rustfront` entry of
`[workspace.dependencies]`. To release:

```bash
# set the new version on both lines of Cargo.toml, then
git commit -am "Release X.Y.Z"
git tag -a vX.Y.Z -m "rustfront and mtest-rs X.Y.Z"
git push origin master vX.Y.Z
```

The tag starts `.github/workflows/release.yml`: it checks that the tag matches
`Cargo.toml`, runs the CI, publishes `rustfront` then `mtest-rs` on crates.io
through Trusted Publishing (no token stored in GitHub), and creates the GitHub
release. Each crate must have this workflow as its trusted publisher on
crates.io: owner `Pyrucast`, repository `rustfront`, workflow `release.yml`,
no environment.

## License

Licensed under either of

- Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE) or
  <https://www.apache.org/licenses/LICENSE-2.0>)
- MIT license ([LICENSE-MIT](LICENSE-MIT) or
  <https://opensource.org/licenses/MIT>)

at your option.

### Contribution

Unless you explicitly state otherwise, any contribution intentionally submitted
for inclusion in this work by you, as defined in the Apache-2.0 license, shall
be dual licensed as above, without any additional terms or conditions.

[MFront]: https://thelfer.github.io/tfel/web/index.html
[MGIS]: https://github.com/thelfer/MFrontGenericInterfaceSupport
