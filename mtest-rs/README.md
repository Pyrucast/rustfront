# mtest-rs

Test an [MFront] behaviour at one material point: read a `.mtest` file,
impose strains (or deformation gradients) and stresses over time, write the
evolution of the strains, stresses and internal state variables in a `.res`
file.

> **mtest-rs is an unofficial, independent reimplementation in Rust of a
> subset of [MTest], which is part of TFEL.** It is built on
> [rustfront](https://crates.io/crates/rustfront). It is not affiliated with the TFEL project, CEA or EDF.
> It copies no code of MTest: it follows MTest's algorithm, as MTest's
> documentation, source and observed behaviour describe it.

It reads the same input files as MTest, takes the same options, writes
result files with the same columns and the same JUnit reports, and fails as
MTest when a check of the test (`@Test`) fails, so that both can be compared,
and one used for the other: see `scripts/try.sh` and `scripts/compare.py` at
the root of the repository.

## Usage

```bash
mtest-rs tension.mtest                       # writes tension.res
mtest-rs tension.mtest --output other.res
mtest-rs --verbose=level0 --xml-output --@library@='"src/libBehaviour.so"' a.mtest b.mtest
```

The options are MTest's:

| Option | |
|---|---|
| `--verbose[=level]` | `quiet` or `level0`: no message for each step |
| `--result-file-output[=true\|false]` | `<name>.res`, true by default; `@OutputFile` writes anyway |
| `--xml-output[=true\|false]` | the JUnit report of the checks, in `<name>.xml` or `@XMLOutputFile`, false by default |
| `--@name@=value` | replaces `@name@` by `value` in the file, in strings too |
| `--@Keyword=value` | the command `@Keyword value;` read before the file |
| `--rounding-direction-mode=ToNearest` | the default rounding, the only one supported |

and `--output <file.res>`, mtest-rs's own, for a single file. The exit code
is 1 when a test fails, or a check of one: as MTest, mtest-rs then writes
its results and its report all the same.

```cpp
@ModellingHypothesis 'Tridimensional';
@Behaviour<generic> 'src/libBehaviour.so' 'Norton';
@MaterialProperty<constant> 'YoungModulus' 200e9;
@MaterialProperty<constant> 'PoissonRatio' 0.3;
@MaterialProperty<constant> 'NortonCoefficient' 5e-69;
@MaterialProperty<constant> 'NortonExponent' 8.2;
@ExternalStateVariable 'Temperature' 293.15;
@ImposedStress 'SXX' {0:0, 1:60e6};
@Times {0, 1 in 5, 100 in 20};
```

Components that are neither imposed a strain nor a stress are free, at zero
stress; in plane strain, `EZZ` is zero. As in MTest, off-diagonal components
are given and written multiplied by √2 (TFEL's convention).

A general behaviour (`@DSL DefaultGenericBehaviour`, …) is driven by its
gradients and thermodynamic forces, whatever they are, as many components of
each, named after its variables as in MTest: `StrainXX`, `TemperatureGradientX`,
`PorosityChange`. Its gradients start from zero, MTest adds no constraint for
the hypothesis and computes no thermal strain, even when its variables are the
strain and the stress.

A small strain behaviour generated for 3D only can be used in another
hypothesis through MTest's wrapper,
`@Behaviour<generic, SmallStrainTridimensionalBehaviourWrapper>` (not in
plane stress): its strain, stress and tangent operator are reduced to the
components of the hypothesis, the others of the strain zero, and each
component of its internal state variables is one of its own, named after
its component in 3D (`ElasticStrainXX`).

A small strain behaviour can be used in large strain in the
`AxisymmetricalGeneralisedPlaneStrain` hypothesis through MTest's other
wrapper, `@Behaviour<generic, LogarithmicStrain1D>`: the unknowns are the
engineering strains ε = F − 1 (`ERR`, `EZZ`, `ETT`) and the first
Piola-Kirchhoff stress, the behaviour is given the logarithmic strains
ln(1 + ε), the thermal strain included, and the stress dual to them,
(1 + ε)·P, and its tangent operator is converted back, as MTest's wrapper
does. The results are those of a finite strain behaviour for MTest: their
header names the deformation gradient and the Cauchy stress, and a
prediction removes no thermal strain.

A cohesive zone model is driven by its opening displacement, `Un Ut1 Ut2`
(`Un Ut` in 2D), and its cohesive force, `Tn Tt1 Tt2`, the normal component
first, both zero at first.

A finite strain behaviour is driven by its deformation gradient, which starts
from the identity, and by its Cauchy stress: `FZZ` is one in plane strain,
and the components of F carry no √2. Each shear stress gives the equations of
two components of F (`SXY` those of `FXY` and `FYX`): one of each pair must
be imposed, usually all six off-diagonal components to zero.

## Supported keywords

| Keyword | Notes |
|---|---|
| `@ModellingHypothesis` | `Tridimensional` by default |
| `@Behaviour<generic>`, `@Model<generic>` | the `generic` interface only, also when no interface is given: small strain behaviours, finite strain ones, general ones, cohesive zone models, point-wise models; for a finite strain one, the options `{stress_measure : CAUCHY\|PK1\|PK2, tangent_operator : DSIG_DF\|DS_DEGL\|DPK1_DF\|DTAU_DDF}`, converted to the Cauchy stress and its derivative with respect to F as MTest does (not in plane stress); the wrappers `<generic, SmallStrainTridimensionalBehaviourWrapper>` and `<generic, LogarithmicStrain1D>` |
| `@MaterialProperty[<constant\|evolution\|function>]` | scalars |
| `@MaterialProperty<generic> 'name' 'library' 'law'` | a material property generated by MFront, evaluated at the evolutions named after its inputs, with the policy None; as in MTest, an evolution usable in functions |
| `@ExternalStateVariable[<constant\|evolution\|function>]` | a scalar, a component of a vector or a tensor by its name (`etaXY`, `v[0]X`), or all of them, `{e1, e2, …}`, in TFEL's order |
| `@ImposedStrain`, `@ImposedStress` `[<evolution\|function>]` | components `EXX`…`EYZ`, `ERR EZZ ETT ERZ`, `S…`; the Cauchy stress for finite strain |
| `@ImposedDeformationGradient` `[<evolution\|function>]` | components `FXX FYY FZZ FXY FYX FXZ FZX FYZ FZY`, `FRR FZZ FTT FRZ FZR` |
| `@ImposedDrivingVariable`, `@ImposedGradient`, `@ImposedThermodynamicForce` | the older or more general names of the three above; the components of a general behaviour (`StrainXX`, `HeatFluxY`, …) |
| `@ImposedOpeningDisplacement`, `@ImposedCohesiveForce` `[<evolution\|function>]` | the components `Un Ut1 Ut2` and `Tn Tt1 Tt2` of a cohesive zone model, `Un Ut` and `Tn Tt` in 2D |
| `@InternalStateVariable` | initial value, `0` or `{…}`; for a whole array, `'omega'`, the value of each element, or `{…}` their values one after the other |
| `@Strain`, `@DeformationGradient`, `@Gradient`, `@OpeningDisplacement`; `@Stress`, `@ThermodynamicForce`, `@CohesiveForce` | `{…}`: the gradients and the stress at the first time, at rest otherwise |
| `@Parameter`, `@IntegerParameter`, `@UnsignedIntegerParameter` | set when loading the behaviour, `b[0]` for an element of an array |
| `@OutOfBoundsPolicy` | `'None'`, `'Warning'` or `'Strict'` |
| `@Times` | `{0, 1 in 10, 2}` |
| `@Real` | a value or an expression, usable in functions |
| `@Evolution[<evolution\|function>]` | a named evolution, usable in functions |
| `@RotationMatrix[<Standard\|Euler\|Miller\|Direction>]` | the material frame of an orthotropic behaviour: `{{…}, {…}, {…}}` by rows, `{ψ, θ, φ}` in radians in the convention of Bunge, `{h, k, l}`, or `{x, y}` in 2D and `{{…}, {…}}` in 3D, the values possibly quoted expressions |
| `@OutputFile`, `@OutputFilePrecision` | 6 digits by default |
| `@OutputFrequency` | `'UserDefinedTimes'`, the default: the results at the times of `@Times`; `'EveryPeriod'`: after every step that converged, sub-steps included |
| `@Test<function>` | `'EXX' 'f' ε`, or `{'EXX':'f', 'SXX':'g', …} ε`: after every step that converged, sub-steps included, the value of a component of the gradients or of the thermodynamic forces, of an internal state variable or one of its components (`ElasticStrainXX`), or of an external state variable, differs by ε at most from the function of `t` and of the evolutions |
| `@Test<file>` | `'file' 'EXX' 2 ε`, or `{'EXX':2, 'SXX':'$3*1e6', …} ε`: the same, against a column of the file (numbered from 1), or a formula of its columns `$n` and of the constants declared before; its rows but the empty ones and the comments `#`, the first one for the initial state, then one per step |
| `@XMLOutputFile` | the JUnit report, with `--xml-output` |
| `@StrainEpsilon`, `@StressEpsilon` | values or quoted expressions, `1e-12` and `1e-3` by default; also `@DeformationGradientEpsilon`, `@DrivingVariableEpsilon`, `@GradientEpsilon`, `@OpeningDisplacementEpsilon`, `@ThermodynamicForceEpsilon`, `@CohesiveForceEpsilon` |
| `@MaximumNumberOfIterations`, `@MaximumNumberOfSubSteps` | `100` and `10` by default |
| `@PredictionPolicy` | `'NoPrediction'` by default, `'LinearPrediction'`, or with the prediction operator of the behaviour `'ElasticPrediction'`, `'SecantOperatorPrediction'`, `'TangentOperatorPrediction'` (not for a finite strain behaviour) |
| `@StiffnessMatrixType` | the operator of the iterations: `'ConsistentTangentOperator'` by default, `'Elastic'`, `'SecantOperator'` or `'TangentOperator'` |
| `@AccelerationAlgorithm`, `@UseCastemAccelerationAlgorithm` | MTest's acceleration algorithms: `'Cast3M'` (or `true`), `'Secant'`, `'AlternateSecant'`, `'CrossedSecant'`, `'Steffensen'`, `'IronsTuck'`, `'AlternateDelta2'`, `'Alternate2Delta'`, `'CrossedDelta2'`, `'Crossed2Delta'`, `'Crossed2Deltabis'`, `'FAnderson'`, `'UAnderson'` |
| `@AccelerationAlgorithmParameter`, `@CastemAccelerationTrigger`, `@CastemAccelerationPeriod` | as MTest: `'AccelerationTrigger'`, but for the Anderson algorithms, 4 by default for Cast3M, 3 for Secant, Steffensen, AlternateDelta2 and CrossedDelta2, 2 for the others, at least 3 for Cast3M, Secant and Steffensen, 2 for the others; `'AccelerationPeriod'` for Cast3M and the Anderson algorithms, 2 by default; `'MethodOrder'` for the Anderson algorithms, 4 by default |
| `@HandleThermalExpansion` | `true` by default, or `false` (see the algorithm) |
| `@CompareToNumericalTangentOperator` | `false` by default, or `true`: at each iteration with the consistent tangent operator, compare it to its centred finite difference, and write the largest difference when above the criterion, as MTest |
| `@NumericalTangentOperatorPerturbationValue`, `@TangentOperatorComparisonCriterion` (or `…Criterium`) | the perturbation of each gradient, 10 × `@StrainEpsilon` by default, and the criterion, 1e7 × `@StressEpsilon` / 1e-3 by default |
| `@Author`, `@Date`, `@Description` | ignored |

An evolution is a constant, a table `{t0:v0, t1:v1, …}` (linear in between,
constant outside), or with `<function>` an expression of `t`: numbers, `t`,
the names of evolutions, `+ - * / ^` (`⋅` for `*`, `**` for `^`), parentheses and `sin cos tan asin acos
atan sinh cosh tanh asinh acosh atanh exp exp2 expm1 log ln log2 log10 log1p
sqrt cbrt abs H` (`H` the Heaviside step), `min max hypot atan2` of two
arguments. The names are those of the
`@Real`, `@Evolution`, material properties, external state variables (each
component by its name) and
imposed components (`EXX` for `@ImposedStrain 'EXX'`) of the whole file, as
in MTest; as in TFEL, a name may hold the index of an element of an array,
`v[0]X`. A value (a time, a component of a table, an
initial value) may be a quoted expression of the constant evolutions
declared before it.

## Differences with MTest

- Only small strain behaviours, finite strain ones, general ones, cohesive
  zone models and point-wise models of the `generic` interface.
- Two mistakes of the MTest of TFEL 5.1 and before in finite strain, fixed in
  TFEL 5.2, which mtest-rs follows: it puts the diagonal of the
  stress in the rows of the shear of the residual (on the same results, it
  then makes one more iteration, and it cannot solve free shear components);
  for an orthotropic behaviour computing a Piola-Kirchhoff stress, it
  converts that stress to the Cauchy one with the deformation gradient of the
  global frame instead of the material one.
- A mistake of the MTest of TFEL 5.1 and before in `@RotationMatrix<Euler>`,
  fixed in TFEL 5.2, which mtest-rs follows: it applies the inverse of the
  rotation of the angles, those of Bunge.
- With `@CompareToNumericalTangentOperator`, MTest (TFEL 5.2
  too) solves with the tangent operator of its last perturbed integration,
  and compares that one: its results change. mtest-rs keeps the operator of
  the iterate, the comparison only writes its message.
- Two mistakes of the Anderson acceleration algorithms of TFEL 5.1, fixed in
  TFEL 5.2, which mtest-rs follows: UAnderson starts its first
  residual from the unknowns reached minus the correction instead of plus,
  which slows it down; when the last residual is negligible, the weights of
  both lose the last iterate.
- MTest computes the weights of the Anderson algorithms in `long double`,
  mtest-rs in `f64`. When the residuals are almost aligned, as in a uniaxial
  test, the weights depend on the round-off, which differs anyway: MTest is
  compiled with fused multiply-adds. Both then converge to the same results
  up to the criteria, after other numbers of iterations.
- No pipe tests, no prediction operator for a finite strain behaviour, no
  rounding mode but the default one.
- Its messages: those of a failed check and of a JUnit report are MTest's,
  the others its own.

## Algorithm

The same as MTest's default one, so that both give the same results:

- the unknowns are the gradients (the strain, the deformation gradient, …) and one
  Lagrange multiplier per imposed component, scaled by the largest term of
  the first tangent operator;
- each step starts from the previous state, or with `@PredictionPolicy
  'LinearPrediction'` from its extrapolation along the last step that
  converged (all the unknowns, multipliers included), or with a prediction
  operator from the state it predicts: the behaviour computes it alone over
  a step of 1, and the system it makes is solved with the stress at the
  beginning of the step, minus the operator times the increment of the
  thermal strain, and the imposed components at the end; when the behaviour
  has none, the step starts from the previous state. It is then solved by
  Newton iterations with the consistent tangent operator, or the operator
  of `@StiffnessMatrixType`;
- with an acceleration algorithm, after each iteration that has not
  converged, the unknowns it reached (multipliers included) become a
  combination of those of the last iterations, weighted from their
  residuals, as MTest's code does (`src/acceleration.rs`). For instance,
  Cast3M's, from the iteration of its trigger then every period, takes the
  combination of the last three whose residuals, combined alike, are the
  closest to zero: their projection on the plane of the differences of the
  residuals, or on their line when these are almost aligned;
- an iteration has converged, never the first one without a prediction,
  when its correction of
  the strain and its residual are below `@StrainEpsilon` and
  `@StressEpsilon`, and every imposed strain and stress is met;
- on failure, the step is halved, and kept halved until the next time of
  `@Times`;
- for a small strain behaviour, the thermal strain α (T − T_ref) is
  subtracted from the strain the behaviour is given, when the test declares
  the evolutions `Temperature` and `ThermalExpansion` (`ThermalExpansion1` to
  `3` for an orthotropic behaviour, in its material frame), even if the
  behaviour does not declare these material properties, with
  `ThermalExpansionReferenceTemperature`, 293.15 by default;
- an orthotropic behaviour with a rotation matrix integrates in its material
  frame: the strains and the stress at the beginning of the step are rotated
  to it, the stress and the tangent operator it computes back to the global
  frame, in which the results are written; its internal state variables stay
  in the material frame.

On the cases of `cases/`, the results of mtest-rs and MTest 5.1.0 agree to
1e-12 relative, both make the same number of iterations at every step,
finite strain aside (see above), and write the same JUnit report.
`scripts/tfel-suite.py`, at the root of the repository, compares them on
TFEL's own MTest tests, those of the other interfaces ported to the generic
one.

## License

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or
[MIT license](LICENSE-MIT) at your option.

[MFront]: https://thelfer.github.io/tfel/web/index.html
[MTest]: https://thelfer.github.io/tfel/web/mtest.html
