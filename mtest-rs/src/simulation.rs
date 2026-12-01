//! The time loop, MTest's: at each step, Newton iterations on the strain
//! components and one Lagrange multiplier per imposed strain, until the
//! stresses of the free components reach the imposed ones (zero by default).

use rustfront::{
    Behaviour, BehaviourData, BehaviourType, FinalState, FiniteStrainTangentOperator, Frame,
    Hypothesis, InitialState, IntegrationOptions, IntegrationType, Rotated, StressMeasure,
    Symmetry, VariableType,
};

use crate::finite_strain;
use crate::input::{components, Evolution, Expected, Imposed, Prediction, Test, Wrapper};

/// What a test gives.
pub struct Results {
    /// The description of each column of the output file, the time aside,
    /// as MTest writes it.
    pub columns: Vec<String>,
    /// The rows of the output file: the time, the gradients (the strain, the
    /// deformation gradient, …), the thermodynamic forces (the stress, …),
    /// the internal state variables, the stored and dissipated energies, at
    /// the initial time then at each time of `@Times`.
    pub rows: Vec<Vec<f64>>,
    /// The outcome of each check of `@Test`, with MTest's messages: the
    /// message of its success, or those of its failures.
    pub checks: Vec<Result<String, Vec<String>>>,
}

/// Runs the test; `quiet` leaves out the messages of each step.
pub fn run(test: &Test, behaviour: &Behaviour, quiet: bool) -> Result<Results, String> {
    let d = behaviour.description();
    // A finite strain behaviour is loaded with the Cauchy stress and its
    // derivative with respect to the deformation gradient, or converted to
    // them. MTest computes the thermal strain of a small strain behaviour
    // only, and adds the constraints of the hypothesis to both.
    let small_strain = d.behaviour_type == BehaviourType::SmallStrain;
    let finite_strain = d.behaviour_type == BehaviourType::FiniteStrain;
    // Another stress measure or tangent operator than the Cauchy stress and
    // its derivative is converted to them, as MTest does, but in plane stress.
    if finite_strain
        && matches!(
            test.hypothesis,
            Hypothesis::PlaneStress | Hypothesis::AxisymmetricalGeneralisedPlaneStress
        )
        && (test.stress_measure != StressMeasure::Cauchy
            || test.finite_strain_tangent_operator
                != FiniteStrainTangentOperator::CauchyByDeformationGradient)
    {
        return Err(format!(
            "`{}`: in the {} hypothesis, only the Cauchy stress and its derivative \
             with respect to the deformation gradient are supported, as in MTest",
            d.name, test.hypothesis
        ));
    }
    if finite_strain && matches!(test.prediction, Prediction::Operator(_)) {
        return Err(format!(
            "`{}`: no prediction operator for a finite strain behaviour, \
             only `NoPrediction` or `LinearPrediction`",
            d.name
        ));
    }
    // A small strain behaviour loaded in 3D, used in the hypothesis of the
    // test as MTest's wrapper does: its strain, its stress and its tangent
    // operator are those of the hypothesis, the other components of the
    // strain zero; each component of its internal state variables is one of
    // its own, named after its component in 3D (`ElasticStrainXX`).
    let tridimensional = test.wrapper == Some(Wrapper::SmallStrainTridimensional);
    let logarithmic = test.wrapper == Some(Wrapper::LogarithmicStrain1D);
    if tridimensional
        && (!small_strain
            || test.rotation.is_some()
            || matches!(
                test.hypothesis,
                Hypothesis::PlaneStress | Hypothesis::AxisymmetricalGeneralisedPlaneStress
            ))
    {
        return Err(format!(
            "`{}`: the behaviour wrapper takes a small strain behaviour, without rotation, \
             in another hypothesis than plane stress, as MTest",
            d.name
        ));
    }
    if logarithmic
        && (!small_strain || test.hypothesis != Hypothesis::AxisymmetricalGeneralisedPlaneStrain)
    {
        return Err(format!(
            "`{}`: the LogarithmicStrain1D wrapper takes a small strain behaviour, in the \
             AxisymmetricalGeneralisedPlaneStrain hypothesis, as MTest",
            d.name
        ));
    }
    // The components of the gradients and of the thermodynamic forces, as
    // MTest names them: `EXX` and `SXX` for a small strain behaviour, `FXX`
    // and `SXX` for a finite strain one, and for a general behaviour those of
    // each variable, with the quantities they make, for the header of the
    // results. The variables of the behaviour have the components of the
    // hypothesis it is loaded for, 3D for a wrapped one.
    let (gradients, forces, quantities) = match d.behaviour_type {
        // With LogarithmicStrain1D, MTest sees a finite strain behaviour.
        BehaviourType::SmallStrain => (
            components("E", VariableType::Stensor, test.hypothesis),
            components("S", VariableType::Stensor, test.hypothesis),
            if logarithmic {
                ["deformation gradient", "Cauchy stress"]
            } else {
                ["strain", "stress"]
            },
        ),
        BehaviourType::FiniteStrain => (
            components("F", VariableType::Tensor, test.hypothesis),
            components("S", VariableType::Stensor, test.hypothesis),
            ["deformation gradient", "Cauchy stress"],
        ),
        // The normal component first, then the tangential ones, as MTest
        // names them, in the hypotheses it supports.
        BehaviourType::CohesiveZoneModel => {
            let tangential: &[&str] = match test.hypothesis {
                Hypothesis::Tridimensional => &["t1", "t2"],
                Hypothesis::PlaneStrain
                | Hypothesis::PlaneStress
                | Hypothesis::GeneralisedPlaneStrain => &["t"],
                _ => {
                    return Err(format!(
                        "`{}`: MTest supports no cohesive zone model in the {} hypothesis",
                        d.name, test.hypothesis
                    ))
                }
            };
            let [gradients, forces] = ["U", "T"].map(|prefix| {
                std::iter::once("n")
                    .chain(tangential.iter().copied())
                    .map(|suffix| format!("{prefix}{suffix}"))
                    .collect()
            });
            (
                gradients,
                forces,
                ["opening displacement", "cohesive force"],
            )
        }
        BehaviourType::General => {
            let [gradients, forces] = [&d.gradients, &d.thermodynamic_forces].map(|variables| {
                variables
                    .list
                    .iter()
                    .flat_map(|v| components(&v.name, v.variable_type, d.hypothesis))
                    .collect()
            });
            (gradients, forces, ["gradients", "thermodynamic forces"])
        }
    };
    // MTest pairs each gradient with a thermodynamic force: the unknowns and
    // the rows of the residual. A finite strain behaviour pairs the shear
    // components of the Cauchy stress with two of the deformation gradient.
    let (n, m) = (gradients.len(), forces.len());
    if !finite_strain && n != m {
        return Err(format!(
            "`{}` has {n} components of gradients and {m} of thermodynamic forces, \
             which MTest pairs: as many are needed",
            d.name
        ));
    }
    // The description of the columns of the results, the time aside.
    let ordinals = [
        "first", "second", "third", "fourth", "fifth", "sixth", "seventh", "eighth", "ninth",
    ];
    let mut columns = Vec::new();
    for (names, quantity) in [(&gradients, quantities[0]), (&forces, quantities[1])] {
        for (i, name) in names.iter().enumerate() {
            columns.push(format!("{}th component of the {quantity} ({name})", i + 1));
        }
    }
    // The variables `@Test` may check, as MTest finds them: the components
    // of the gradients and of the thermodynamic forces, those of the
    // internal state variables, then the external state variables.
    let mut checked: Vec<String> = gradients.iter().chain(&forces).cloned().collect();
    // The internal state variables, and where each starts and how many
    // components it has, by name, as the test gives their initial values.
    let mut internal = Vec::new();
    for v in &d.internal_state_variables.list {
        let names = components(&v.name, v.variable_type, d.hypothesis);
        checked.extend(names.iter().cloned());
        if tridimensional {
            internal.extend(
                names
                    .iter()
                    .enumerate()
                    .map(|(j, c)| (c.clone(), v.offset + j, 1)),
            );
        } else {
            internal.push((v.name.clone(), v.offset, v.size));
        }
        for (j, name) in names.into_iter().enumerate() {
            columns.push(
                if tridimensional || v.variable_type == VariableType::Scalar {
                    name
                } else {
                    format!(
                        "{} component of internal variable '{}' ({name})",
                        ordinals[j], v.name
                    )
                },
            );
        }
    }
    columns.extend(["stored energy".to_owned(), "dissipated energy".to_owned()]);

    // The external state variables, in the order of the behaviour, each
    // component by its name, as the test gives them.
    let names: Vec<String> = d
        .external_state_variables
        .list
        .iter()
        .flat_map(|v| components(&v.name, v.variable_type, d.hypothesis))
        .collect();
    if let Some((name, _)) = test
        .external_state_variables
        .iter()
        .find(|(name, _)| !names.contains(name))
    {
        return Err(format!(
            "`{}` has no external state variable `{name}`",
            d.name
        ));
    }
    let given = |name: &str| {
        test.external_state_variables
            .iter()
            .rev()
            .find(|(n, _)| n == name)
            .map(|(_, evolution)| evolution)
    };
    let mut external = Vec::new();
    for name in names {
        external.push(
            given(&name)
                .ok_or_else(|| format!("the external state variable `{name}` is not given"))?,
        );
        checked.push(name);
    }
    // Where the value of each check sits among them, and the kind of the
    // check, as MTest names it in its messages.
    let checks = test
        .checks
        .iter()
        .map(|check| {
            let index = checked
                .iter()
                .position(|n| *n == check.variable)
                .ok_or_else(|| {
                    format!(
                        "`@Test`: `{}` is not a variable of `{}`: {}",
                        check.variable,
                        d.name,
                        checked.join(", ")
                    )
                })?;
            let kind = match check.expected {
                Expected::Function(_) => "AnalyticalTest",
                Expected::Rows(_) => "ReferenceFileComparisonTest",
            };
            Ok((index, kind))
        })
        .collect::<Result<Vec<(usize, &str)>, String>>()?;

    // The material properties, in the order of the behaviour.
    let declared = |name: &str| d.material_properties.list.iter().any(|v| v.name == name);
    // The thermal expansion coefficients are used by mtest-rs, as by MTest.
    let thermal = [
        "ThermalExpansion",
        "ThermalExpansion1",
        "ThermalExpansion2",
        "ThermalExpansion3",
    ];
    if let Some((name, _)) = test
        .material_properties
        .iter()
        .find(|(name, _)| !declared(name) && !thermal.contains(&name.as_str()))
    {
        return Err(format!("`{}` has no material property `{name}`", d.name));
    }
    let mut material = Vec::new();
    for v in &d.material_properties.list {
        let (_, evolution) = test
            .material_properties
            .iter()
            .rev()
            .find(|(name, _)| *name == v.name)
            .ok_or_else(|| format!("the material property `{}` is not given", v.name))?;
        material.push(evolution);
    }
    // The values of evolutions at a time.
    let values = |evolutions: &[&Evolution], time: f64| -> Result<Vec<f64>, String> {
        evolutions.iter().map(|e| e.value(time)).collect()
    };

    // The initial internal state variables: zero unless given. As MTest, a
    // name without its index, `omega`, gives the elements of an array,
    // `omega[0]`, `omega[1]`, …, the same values, or each its own, one after
    // the other.
    let mut isv0 = vec![0.0; d.internal_state_variables.size];
    for (name, given) in &test.internal_state_variables {
        let element = |n: &str| {
            n.strip_prefix(name.as_str())
                .and_then(|index| index.strip_prefix('['))
                .and_then(|index| index.strip_suffix(']'))
                .is_some_and(|index| !index.is_empty() && index.bytes().all(|b| b.is_ascii_digit()))
        };
        let selected: Vec<&(String, usize, usize)> =
            match internal.iter().find(|(n, _, _)| n == name) {
                Some(variable) => vec![variable],
                None => internal.iter().filter(|(n, _, _)| element(n)).collect(),
            };
        let Some(&&(_, _, size)) = selected.first() else {
            return Err(format!(
                "`{}` has no internal state variable `{name}`",
                d.name
            ));
        };
        let values = if given.len() == size {
            given.repeat(selected.len())
        } else {
            given.clone()
        };
        if values.len() != size * selected.len() {
            return Err(format!(
                "`{name}` has {} components, {} given",
                size * selected.len(),
                given.len()
            ));
        }
        for (&(_, offset, size), values) in selected.into_iter().zip(values.chunks(size)) {
            isv0[offset..offset + size].copy_from_slice(values);
        }
    }

    // The constraints, in MTest's order: those of the file, then those the
    // hypothesis adds. Each imposed strain has a Lagrange multiplier, stored
    // after the strain components among the unknowns.
    let zero = Evolution::Number(0.0);
    let mut constraints: Vec<(Imposed, usize, &Evolution)> = Vec::new();
    for (kind, component, evolution) in &test.imposed {
        let (names, what) = match kind {
            Imposed::Strain => (&gradients, "gradients"),
            Imposed::Stress => (&forces, "thermodynamic forces"),
        };
        let i = names.iter().position(|c| c == component).ok_or_else(|| {
            format!(
                "`{component}` is not a component of the {what} of `{}` in the {} \
                 hypothesis: {}",
                d.name,
                test.hypothesis,
                names.join(", ")
            )
        })?;
        if constraints.iter().any(|(_, c, _)| *c == i) {
            return Err(format!("`{component}`: this component is already imposed"));
        }
        constraints.push((*kind, i, evolution));
    }
    // For a small or finite strain behaviour, as MTest. Plane strain: EZZ is
    // zero, FZZ one. Plane stress, and axisymmetrical generalised plane
    // stress: the behaviour handles the out-of-plane strain, MTest imposes
    // the gradient at rest and a zero stress on that component, or, in
    // axisymmetrical generalised plane stress, the evolution `AxialStress`
    // when there is one.
    let added: &[(Imposed, usize)] = match test.hypothesis {
        _ if !small_strain && !finite_strain => &[],
        Hypothesis::PlaneStrain => &[(Imposed::Strain, 2)],
        Hypothesis::PlaneStress => &[(Imposed::Strain, 2), (Imposed::Stress, 2)],
        Hypothesis::AxisymmetricalGeneralisedPlaneStress => {
            &[(Imposed::Strain, 1), (Imposed::Stress, 1)]
        }
        _ => &[],
    };
    for &(_, i) in added {
        if constraints.iter().any(|(_, c, _)| *c == i) {
            return Err(format!(
                "`{}` cannot be imposed in the {} hypothesis",
                gradients[i], test.hypothesis
            ));
        }
    }
    let rest = Evolution::Number(if finite_strain { 1.0 } else { 0.0 });
    let stress = match test.hypothesis {
        Hypothesis::AxisymmetricalGeneralisedPlaneStress => test
            .external_state_variables
            .iter()
            .find_map(|(name, evolution)| (name == "AxialStress").then_some(evolution))
            .unwrap_or(&zero),
        _ => &zero,
    };
    constraints.extend(added.iter().map(|&(kind, i)| {
        let value = match kind {
            Imposed::Strain => &rest,
            Imposed::Stress => stress,
        };
        (kind, i, value)
    }));
    let multipliers = constraints
        .iter()
        .filter(|(kind, _, _)| *kind == Imposed::Strain)
        .count();
    let unknowns = n + multipliers;

    // As MTest, the thermal strain of a small strain behaviour, subtracted
    // from the strain it is given: α (T − T_ref) on the diagonal, from the
    // temperature and the coefficients `ThermalExpansion` (the same in the
    // three directions) or, for an orthotropic behaviour, `ThermalExpansion1`
    // to `3` in its material frame.
    let coefficients: Vec<&Evolution> = match d.symmetry {
        Symmetry::Isotropic => [thermal[0]; 3],
        Symmetry::Orthotropic => [thermal[1], thermal[2], thermal[3]],
    }
    .iter()
    .filter_map(|name| {
        let property = test.material_properties.iter().find(|(n, _)| n == name);
        property.map(|(_, evolution)| evolution)
    })
    .collect();
    // Only when the test gives the temperature and every coefficient.
    let temperature = given("Temperature")
        .filter(|_| small_strain && test.handle_thermal_expansion && coefficients.len() == 3);
    let thermal_strain = |time: f64| -> Result<Vec<f64>, String> {
        let mut e = vec![0.0; n];
        if let Some(temperature) = temperature {
            let difference = temperature.value(time)? - test.reference_temperature;
            for i in 0..3 {
                e[i] = coefficients[i].value(time)? * difference;
            }
            if let (Some(r), Symmetry::Orthotropic) = (&test.rotation, d.symmetry) {
                behaviour
                    .rotate(Rotated::Gradients, r, Frame::Global, &mut e)
                    .expect("the strain of an orthotropic small strain behaviour rotates");
            }
        }
        Ok(e)
    };

    // The state at the first time: at rest, or as the test gives it. The
    // unknowns are the strains (or the deformation gradient, the identity at
    // rest: its first three components are its diagonal), then the
    // multipliers.
    let mut u0 = vec![0.0; unknowns];
    if finite_strain {
        u0[..3].fill(1.0);
    }
    let mut stress0 = vec![0.0; m];
    for (initial, values, what) in [
        (&test.initial_gradients, &mut u0[..n], "gradients"),
        (&test.initial_stress, &mut stress0[..], "stress"),
    ] {
        if let Some(initial) = initial {
            if initial.len() != values.len() {
                return Err(format!(
                    "the initial {what} has {} values, {} expected",
                    initial.len(),
                    values.len()
                ));
            }
            values.copy_from_slice(initial);
        }
    }
    // Where each stress component goes in the residual, as MTest assembles
    // it: in its own row for a small strain behaviour; for a finite strain
    // one, the diagonal in the rows of the diagonal of F, and each shear in
    // the two rows of its components of F (σxy in FXY and FYX), the rows of
    // the tangent operator likewise. The MTest of TFEL 5.1 and before puts
    // the diagonal (σxx) in the rows of the shear, which only its tangent
    // operator gets right; fixed in TFEL's master branch, followed here.
    // With imposed shear components, the multipliers absorb the difference:
    // the same results, one more iteration for that MTest.
    let mut stress_rows = Vec::new();
    for s in 0..m {
        if finite_strain && s >= 3 {
            stress_rows.push((2 * s - 3, s));
            stress_rows.push((2 * s - 2, s));
        } else {
            stress_rows.push((s, s));
        }
    }
    // Where the blocks of the tangent operator go in MTest's m × n matrix,
    // but for a finite strain behaviour, whose block is converted as a whole
    // and may name a variable it does not have (the Green-Lagrange strain):
    // those of the
    // derivative of a thermodynamic force with respect to a gradient, at
    // their place among them, as (start in the tangent operator, first row,
    // rows, first column, columns). MTest leaves the others out, those of an
    // internal or external state variable. A small strain behaviour has one
    // block, the whole matrix.
    let mut blocks = Vec::new();
    let mut start = 0;
    for (of, with_respect_to) in d.tangent_operator_blocks.iter().filter(|_| !finite_strain) {
        let find = |variables: &rustfront::Variables, name: &str| {
            variables.list.iter().find(|v| v.name == name).cloned()
        };
        let size = |name: &str| {
            [
                &d.gradients,
                &d.thermodynamic_forces,
                &d.internal_state_variables,
                &d.external_state_variables,
            ]
            .into_iter()
            .find_map(|variables| find(variables, name))
            .expect("rustfront describes the variables of the blocks")
            .size
        };
        if let (Some(f), Some(g)) = (
            find(&d.thermodynamic_forces, of),
            find(&d.gradients, with_respect_to),
        ) {
            blocks.push((start, f.offset, f.size, g.offset, g.size));
        }
        start += size(of) * size(with_respect_to);
    }
    let (mut stored_energy, mut dissipated_energy) = (0.0, 0.0);
    let mut k: Vec<f64>;
    // MTest scales the multipliers by the largest term of the first tangent
    // operator it assembles, and keeps that factor for the whole test.
    let mut normalisation: Option<f64> = None;
    let mut rows = Vec::new();
    // The failures of each check, and the number of the step, from 1, as
    // MTest counts the steps that converged.
    let mut failures = vec![Vec::new(); checks.len()];
    let mut period = 1;
    // A value as C++ streams write it by default, as in MTest's messages:
    // six significant digits, with an exponent below 1e-4 and from 1e6.
    let general = |v: f64| -> String {
        let scientific = format!("{v:.5e}");
        let Some((mantissa, exponent)) = scientific.split_once('e') else {
            return scientific;
        };
        let exponent: i32 = exponent.parse().expect("Rust writes an integer exponent");
        // The zeros after the decimal point, which C++ leaves out.
        let trim = |s: &str| {
            if s.contains('.') {
                s.trim_end_matches('0').trim_end_matches('.').to_owned()
            } else {
                s.to_owned()
            }
        };
        if (-4..6).contains(&exponent) {
            trim(&format!("{v:.*}", (5 - exponent).unsigned_abs() as usize))
        } else {
            let sign = if exponent < 0 { '-' } else { '+' };
            format!("{}e{sign}{:02}", trim(mantissa), exponent.abs())
        }
    };
    // The current time, the index of the next time of `@Times`, the current
    // step: halved on failure and kept afterwards, as MTest does, until the
    // next time of `@Times`.
    let mut t = test.times[0];
    let mut next = 1;
    let mut dt = test.times[1] - t;
    let mut sub_steps = 0;
    // Whether to write the state: at the first time, then at each time of
    // `@Times`, as MTest by default, or after every step that converged with
    // `@OutputFrequency 'EveryPeriod'`.
    let mut write = true;
    // The unknowns at the beginning of the last step that converged, and its
    // length: none before the first one.
    let mut previous: Option<(Vec<f64>, f64)> = None;
    // The acceleration algorithm, which remembers the last iterations from
    // one step to the next.
    let mut acceleration = test.acceleration.clone();
    loop {
        if write {
            let mut row = vec![t];
            row.extend(&u0[..n]);
            row.extend(&stress0);
            row.extend(&isv0);
            row.extend([stored_energy, dissipated_energy]);
            rows.push(row);
        }
        if next == test.times.len() {
            let checks = failures
                .into_iter()
                .zip(test.checks.iter().zip(&checks))
                .map(|(failures, (check, (_, kind)))| {
                    if failures.is_empty() {
                        Ok(format!(
                            "{kind}::check : comparison for variable '{}' was successfull for \
                             all times (criterion '{}')",
                            check.variable,
                            general(check.criterion)
                        ))
                    } else {
                        Err(failures)
                    }
                })
                .collect();
            return Ok(Results {
                columns,
                rows,
                checks,
            });
        }
        let end = test.times[next];
        let target = (t + dt).min(end);
        let (material0, material1) = (values(&material, t)?, values(&material, target)?);
        let (thermal0, thermal1) = (thermal_strain(t)?, thermal_strain(target)?);
        let (external0, external1) = (values(&external, t)?, values(&external, target)?);
        let imposed = constraints
            .iter()
            .map(|(_, _, evolution)| evolution.value(target))
            .collect::<Result<Vec<f64>, String>>()?;
        // The iterations start from the previous state, or with a linear
        // prediction, as MTest, from its extrapolation along the last step.
        let mut u1 = match &previous {
            Some((before, length)) if test.prediction == Prediction::Linear => u0
                .iter()
                .zip(before)
                .map(|(u, b)| u + (u - b) * (target - t) / length)
                .collect(),
            _ => u0.clone(),
        };
        // The behaviour integrated over `dt` from the beginning of the step to
        // the gradients `u1` (the unknowns, but the multipliers), asked for
        // `integration_type`: the stress and the tangent operator as MTest
        // assembles them, the energies, and the internal state variables in
        // `isv1`; or why the behaviour fails to integrate.
        type Integrated = (Vec<f64>, Vec<f64>, (f64, f64));
        let integrate = |u1: &[f64],
                         dt: f64,
                         integration_type: IntegrationType,
                         isv1: &mut [f64]|
         -> Result<Result<Integrated, String>, String> {
            // LogarithmicStrain1D gives the behaviour the logarithmic strains
            // ln(1 + ε), the thermal strain included, and the stress dual to
            // them, (1 + ε)·P, as MTest's wrapper, which fails when 1 + ε is
            // not positive.
            if logarithmic
                && u0[..n]
                    .iter()
                    .chain(&u1[..n])
                    .chain(&thermal0)
                    .chain(&thermal1)
                    .any(|e| 1.0 + e < f64::EPSILON)
            {
                return Ok(Err(
                    "LogarithmicStrain1D: a strain is not above -1".to_owned()
                ));
            }
            let strain = |e: &f64| if logarithmic { e.ln_1p() } else { *e };
            // The strain the behaviour sees: without the thermal strain, the
            // other components of a wrapped behaviour zero.
            let mut g0: Vec<f64> = u0[..n].iter().map(strain).collect();
            let mut g1: Vec<f64> = u1[..n].iter().map(strain).collect();
            g0.resize(d.gradients.size, 0.0);
            g1.resize(d.gradients.size, 0.0);
            for (g, e) in g0
                .iter_mut()
                .zip(&thermal0)
                .chain(g1.iter_mut().zip(&thermal1))
            {
                *g -= strain(e);
            }
            // For finite strain, the stress the behaviour expects, from the
            // Cauchy stress.
            let mut sig0 = if finite_strain {
                finite_strain::from_cauchy(test.stress_measure, &stress0, &g0)
            } else if logarithmic {
                stress0
                    .iter()
                    .zip(&u0[..n])
                    .map(|(s, e)| s * (1.0 + e))
                    .collect()
            } else {
                stress0.clone()
            };
            sig0.resize(d.thermodynamic_forces.size, 0.0);
            // An orthotropic behaviour integrates in its material frame, as
            // in MTest: the gradients and the stress at the beginning of the
            // step are rotated to it, the stress and the tangent operator it
            // computes back to the global frame. The internal state variables
            // stay in the material frame.
            if let Some(r) = &test.rotation {
                behaviour
                    .rotate(Rotated::Gradients, r, Frame::Material, &mut g0)
                    .and_then(|()| {
                        behaviour.rotate(Rotated::Gradients, r, Frame::Material, &mut g1)
                    })
                    .and_then(|()| {
                        behaviour.rotate(
                            Rotated::ThermodynamicForces,
                            r,
                            Frame::Material,
                            &mut sig0,
                        )
                    })
                    .map_err(|e| e.to_string())?;
            }
            let mut forces = vec![0.0; d.thermodynamic_forces.size];
            let mut tangent = vec![0.0; d.tangent_operator_size];
            // As MGIS by default: the behaviour may not propose a larger step.
            // A behaviour that does not compute the energies leaves them as
            // they were at the beginning of the step.
            let mut data = BehaviourData {
                dt,
                rdt: 1.0,
                k: &mut tangent,
                speed_of_sound: 0.0,
                s0: InitialState {
                    gradients: &g0,
                    thermodynamic_forces: &sig0,
                    material_properties: &material0,
                    internal_state_variables: &isv0,
                    stored_energy,
                    dissipated_energy,
                    external_state_variables: &external0,
                    ..Default::default()
                },
                s1: FinalState {
                    gradients: &g1,
                    thermodynamic_forces: &mut forces,
                    material_properties: &material1,
                    internal_state_variables: isv1,
                    stored_energy,
                    dissipated_energy,
                    external_state_variables: &external1,
                    ..Default::default()
                },
            };
            let options = IntegrationOptions {
                integration_type,
                compute_speed_of_sound: false,
            };
            if let Err(e) = behaviour.integrate(&mut data, options) {
                return Ok(Err(e.to_string()));
            }
            let energies = (data.s1.stored_energy, data.s1.dissipated_energy);
            if let Some(r) = &test.rotation {
                behaviour
                    .rotate(Rotated::ThermodynamicForces, r, Frame::Global, &mut forces)
                    .and_then(|()| {
                        behaviour.rotate(Rotated::TangentOperator, r, Frame::Global, &mut tangent)
                    })
                    .map_err(|e| e.to_string())?;
            }
            // For finite strain, the Cauchy stress and its derivative with
            // respect to the deformation gradient, MTest's unknowns; else the
            // blocks of the tangent operator at their place, those of a
            // wrapped behaviour reduced to the components of the hypothesis.
            let (mut stress, mut k) = if finite_strain {
                finite_strain::to_cauchy(
                    test.stress_measure,
                    test.finite_strain_tangent_operator,
                    &forces,
                    &tangent,
                    &u0[..n],
                    &u1[..n],
                )
            } else {
                let mut k = vec![0.0; m * n];
                for &(start, row, rows, column, columns) in &blocks {
                    let kept = columns.min(n - column);
                    for i in 0..rows.min(m - row) {
                        let block = &tangent[start + columns * i..start + columns * i + kept];
                        k[n * (row + i) + column..n * (row + i) + column + kept]
                            .copy_from_slice(block);
                    }
                }
                forces.truncate(m);
                (forces, k)
            };
            // LogarithmicStrain1D: back to the first Piola-Kirchhoff stress
            // and its derivative with respect to ε, as MTest's wrapper, from
            // the strain and the stress at the beginning of the step for a
            // prediction operator.
            if logarithmic {
                for (s, e) in stress.iter_mut().zip(&u1[..n]) {
                    *s /= 1.0 + e;
                }
                if integration_type != IntegrationType::IntegrationNoTangentOperator {
                    let prediction = matches!(
                        integration_type,
                        IntegrationType::PredictionElasticOperator
                            | IntegrationType::PredictionSecantOperator
                            | IntegrationType::PredictionTangentOperator
                    );
                    let (e, s) = if prediction {
                        (&u0[..n], &stress0[..])
                    } else {
                        (&u1[..n], &stress[..])
                    };
                    for i in 0..n {
                        for j in 0..n {
                            let v = &mut k[n * i + j];
                            *v = if i == j {
                                (-s[i] + *v / (1.0 + e[i])) / (1.0 + e[i])
                            } else {
                                *v / ((1.0 + e[i]) * (1.0 + e[j]))
                            };
                        }
                    }
                }
            }
            Ok(Ok((stress, k, energies)))
        };
        let mut stress1 = vec![0.0; m];
        let mut isv1 = isv0.clone();
        let mut iterations = 0;
        // With a prediction operator, as MTest, the iterations start from
        // the state it predicts: the first pass of the loop asks the
        // behaviour for that operator alone, over a step of 1, and solves
        // the system it makes with the residual at the beginning of the step,
        // without counting as an iteration.
        let mut predicting = match test.prediction {
            Prediction::Operator(operator) if unknowns > 0 => Some(operator),
            _ => None,
        };
        let outcome = loop {
            iterations += usize::from(predicting.is_none());
            // A point-wise model, without gradients, computes no operator.
            let integration_type = if unknowns == 0 {
                IntegrationType::IntegrationNoTangentOperator
            } else {
                predicting.unwrap_or(test.stiffness)
            };
            let dt = if predicting.is_some() {
                1.0
            } else {
                target - t
            };
            let energies;
            (stress1, k, energies) = match integrate(&u1, dt, integration_type, &mut isv1)? {
                Ok(integrated) => integrated,
                // As MTest, without prediction when the behaviour has none.
                Err(_) if predicting.is_some() => {
                    predicting = None;
                    continue;
                }
                Err(e) => break Err(e),
            };
            // As MTest, the consistent tangent operator compared to its
            // centred finite difference, each gradient perturbed in turn from
            // the same beginning of the step; the outcome is only reported.
            if test.compare_tangent
                && integration_type == IntegrationType::IntegrationConsistentTangentOperator
            {
                let mut numerical = vec![0.0; m * n];
                let mut failed = false;
                'gradients: for j in 0..n {
                    let mut stresses = Vec::new();
                    for perturbation in [test.perturbation, -test.perturbation] {
                        let mut u = u1.clone();
                        u[j] += perturbation;
                        match integrate(&u, dt, integration_type, &mut isv0.clone())? {
                            Ok((stress, _, _)) => stresses.push(stress),
                            Err(_) => {
                                failed = true;
                                break 'gradients;
                            }
                        }
                    }
                    for i in 0..m {
                        numerical[n * i + j] =
                            (stresses[0][i] - stresses[1][i]) / (2.0 * test.perturbation);
                    }
                }
                // The largest difference, the first one row by row.
                let (mut error, mut at) = (0.0, (0, 0));
                for i in 0..m {
                    for j in 0..n {
                        let e = (k[n * i + j] - numerical[n * i + j]).abs();
                        if e > error {
                            (error, at) = (e, (i, j));
                        }
                    }
                }
                let matrix = |values: &[f64]| -> String {
                    let row = |row: &[f64]| -> String {
                        row.iter()
                            .map(|v| general(*v))
                            .collect::<Vec<_>>()
                            .join(" ")
                    };
                    values.chunks(n).map(row).collect::<Vec<_>>().join("\n")
                };
                if failed {
                    println!("Numerical evalution of tangent operator failed.\n");
                } else if error > test.tangent_criterion {
                    println!(
                        "Comparison to numerical jacobian failed (error : {} for ({},{}), \
                         criterium {}).\nTangent operator returned by the behaviour : \n{}\n\
                         Numerical tangent operator (perturbation value : {}) : \n{}",
                        general(error),
                        at.0,
                        at.1,
                        general(test.tangent_criterion),
                        matrix(&k),
                        general(test.perturbation),
                        matrix(&numerical)
                    );
                }
            }
            // Nothing to solve, as for a point-wise model: MTest integrates
            // once, without Newton iterations.
            if unknowns == 0 {
                break Ok(energies);
            }
            // The prediction solves with the stress at the beginning of the
            // step, minus, for a small strain behaviour, the increment of
            // the thermal strain through the operator; not with
            // LogarithmicStrain1D, a finite strain behaviour for MTest.
            if predicting.is_some() {
                stress1.clone_from(&stress0);
                if small_strain && !logarithmic {
                    for (i, s) in stress1.iter_mut().enumerate() {
                        for j in 0..n {
                            *s -= k[n * i + j] * (thermal1[j] - thermal0[j]);
                        }
                    }
                }
            }
            let a = *normalisation.get_or_insert_with(|| k.iter().fold(0.0, |m, v| m.max(v.abs())));

            // MTest's system: the tangent operator bordered by the imposed
            // strains, and the residual: the stress minus the imposed
            // stresses and the multipliers, then the gaps to the imposed
            // strains.
            let mut system = vec![0.0; unknowns * unknowns];
            let mut residual = vec![0.0; unknowns];
            for &(row, s) in &stress_rows {
                system[unknowns * row..unknowns * row + n].copy_from_slice(&k[n * s..n * (s + 1)]);
                residual[row] = stress1[s];
            }
            let mut multiplier = n;
            for (&(kind, c, _), value) in constraints.iter().zip(&imposed) {
                match kind {
                    Imposed::Stress => residual[c] -= value,
                    Imposed::Strain => {
                        system[unknowns * multiplier + c] -= a;
                        system[unknowns * c + multiplier] -= a;
                        residual[c] -= a * u1[multiplier];
                        residual[multiplier] -= a * (u1[c] - value);
                        multiplier += 1;
                    }
                }
            }

            // δu = system⁻¹·residual: Gauss elimination with partial
            // pivoting, then u1 −= δu. `system` is row major, of
            // `unknowns` × `unknowns` values.
            let size = unknowns;
            let mut delta = residual.clone();
            let mut singular = false;
            for c in 0..size {
                // The row of the largest value of the column, from row c.
                let mut pivot = c;
                for row in c + 1..size {
                    if system[size * row + c].abs() > system[size * pivot + c].abs() {
                        pivot = row;
                    }
                }
                if system[size * pivot + c] == 0.0 {
                    singular = true;
                    break;
                }
                for j in 0..size {
                    system.swap(size * c + j, size * pivot + j);
                }
                delta.swap(c, pivot);
                for row in c + 1..size {
                    let factor = system[size * row + c] / system[size * c + c];
                    for j in c..size {
                        system[size * row + j] -= factor * system[size * c + j];
                    }
                    delta[row] -= factor * delta[c];
                }
            }
            if singular {
                break Err("singular system".to_owned());
            }
            for row in (0..size).rev() {
                let known: f64 = (row + 1..size)
                    .map(|j| system[size * row + j] * delta[j])
                    .sum();
                delta[row] = (delta[row] - known) / system[size * row + row];
            }
            for (u, d) in u1.iter_mut().zip(&delta) {
                *u -= d;
            }
            if predicting.take().is_some() {
                continue;
            }

            // MTest's criteria: never at the first iteration without a
            // prediction, then the correction and the residual of this
            // iteration on the strain components, and every constraint.
            let correction = delta[..n].iter().fold(0.0_f64, |m, d| m.max(d.abs()));
            let largest = residual[..n].iter().fold(0.0_f64, |m, r| m.max(r.abs()));
            let converged = (iterations > 1 || test.prediction != Prediction::None)
                && correction <= test.strain_epsilon
                && largest <= test.stress_epsilon
                && constraints
                    .iter()
                    .zip(&imposed)
                    .all(|(&(kind, c, _), value)| match kind {
                        Imposed::Strain => (u1[c] - value).abs() < test.strain_epsilon,
                        Imposed::Stress => (stress1[c] - value).abs() < test.stress_epsilon,
                    });
            if converged {
                break Ok(energies);
            }
            if iterations == test.maximum_iterations
                || !correction.is_finite()
                || !largest.is_finite()
            {
                break Err(format!(
                    "no convergence after {iterations} iterations (residual {largest:e})"
                ));
            }

            // As MTest, after an iteration that has not converged, its
            // acceleration algorithm.
            if let Some(acceleration) = &mut acceleration {
                acceleration.accelerate(
                    iterations,
                    &mut u1,
                    &delta,
                    &residual,
                    test.strain_epsilon,
                    test.stress_epsilon,
                );
            }
        };
        match outcome {
            Ok(energies) => {
                write = test.output_every_period;
                if !quiet {
                    let done = if unknowns == 0 {
                        "integrated".to_owned()
                    } else {
                        format!("{iterations} iteration(s)")
                    };
                    println!("from {t} to {target}: {done}");
                }
                previous = Some((u0, target - t));
                (u0, stress0, isv0) = (u1, stress1, isv1);
                (stored_energy, dissipated_energy) = energies;
                // The checks, at the end of the step, as MTest: an absolute
                // difference.
                let values = [&u0[..n], &stress0[..], &isv0[..], &external1[..]].concat();
                for ((check, &(index, kind)), failures) in
                    test.checks.iter().zip(&checks).zip(&mut failures)
                {
                    let value = values[index];
                    let expected = match &check.expected {
                        Expected::Function(function) => Some(function.value(target)?),
                        Expected::Rows(rows) => rows.get(period).copied(),
                    };
                    if !value.is_finite() || expected.is_some_and(|e| !e.is_finite()) {
                        return Err(format!(
                            "{kind}::check: invalid value of `{}` or of its expected value at {target}",
                            check.variable
                        ));
                    }
                    let detail = match expected {
                        None => format!("reference value is not available for period  '{period}'"),
                        Some(e) if (value - e).abs() > check.criterion => format!(
                            "computed value: '{}', expected value: '{}', error: '{}', \
                             criterion '{}'",
                            general(value),
                            general(e),
                            general((value - e).abs()),
                            general(check.criterion)
                        ),
                        Some(_) => continue,
                    };
                    failures.push(format!(
                        "{kind}::check : comparison for variable '{}' failed for time '{}' \
                         ({detail})",
                        check.variable,
                        general(target)
                    ));
                }
                period += 1;
                t = target;
                if end - t <= 1e-12 * end.abs().max(1.0) {
                    write = true;
                    t = end;
                    next += 1;
                    sub_steps = 0;
                    if next < test.times.len() {
                        dt = test.times[next] - t;
                    }
                }
            }
            Err(e) => {
                write = false;
                sub_steps += 1;
                if sub_steps == test.maximum_sub_steps {
                    return Err(format!(
                        "from {t} to {target}: {e}, after {sub_steps} sub-steps"
                    ));
                }
                if !quiet {
                    println!("from {t} to {target}: {e}, halving the time step");
                }
                dt /= 2.0;
            }
        }
    }
}
