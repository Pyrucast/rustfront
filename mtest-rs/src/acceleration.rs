//! MTest's acceleration algorithms of the Newton iterations: after an
//! iteration that has not converged, the unknowns it reached are replaced by
//! a combination of those of the last iterations, weighted from their
//! residuals. Each algorithm is MTest's (`mtest/src/*AccelerationAlgorithm.cxx`,
//! and `TFEL/Math/AccelerationAlgorithms` for the Anderson ones), operation
//! by operation, with TFEL's master branch for two mistakes of TFEL 5.1: the
//! first iterate of `UAnderson`, and the Anderson weights when the last
//! residual is negligible. The Anderson weights are computed with `f64`,
//! where TFEL uses `long double`: when the residuals are almost aligned, as
//! in a uniaxial test, their combination differs from MTest's in its last
//! digits, as it does anyway, MTest being compiled with fused multiply-adds,
//! and the next iterations amplify it.

/// An acceleration algorithm of MTest.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Algorithm {
    Cast3M,
    Secant,
    AlternateSecant,
    CrossedSecant,
    Steffensen,
    IronsTuck,
    AlternateDelta2,
    Alternate2Delta,
    CrossedDelta2,
    Crossed2Delta,
    Crossed2Deltabis,
    FAnderson,
    UAnderson,
}

/// The algorithms by the names `@AccelerationAlgorithm` gives them.
const ALGORITHMS: [(&str, Algorithm); 13] = [
    ("Cast3M", Algorithm::Cast3M),
    ("Secant", Algorithm::Secant),
    ("AlternateSecant", Algorithm::AlternateSecant),
    ("CrossedSecant", Algorithm::CrossedSecant),
    ("Steffensen", Algorithm::Steffensen),
    ("IronsTuck", Algorithm::IronsTuck),
    ("AlternateDelta2", Algorithm::AlternateDelta2),
    ("Alternate2Delta", Algorithm::Alternate2Delta),
    ("CrossedDelta2", Algorithm::CrossedDelta2),
    ("Crossed2Delta", Algorithm::Crossed2Delta),
    ("Crossed2Deltabis", Algorithm::Crossed2Deltabis),
    ("FAnderson", Algorithm::FAnderson),
    ("UAnderson", Algorithm::UAnderson),
];

/// The machine epsilon of the `long double` of TFEL's Anderson algorithms,
/// x87's extended precision: 2⁻⁶³.
const LONG_DOUBLE_EPSILON: f64 = 1.084_202_172_485_504_4e-19;

/// An acceleration algorithm, its parameters, and what it remembers of the
/// iterations: from one step to the next, as MTest, but for the Anderson
/// algorithms, which start anew at each step.
#[derive(Clone, Debug)]
pub struct Acceleration {
    pub algorithm: Algorithm,
    /// `AccelerationTrigger`: the first iteration accelerated, but for the
    /// Anderson algorithms.
    pub trigger: usize,
    /// The number of iterations from one acceleration to the next:
    /// `AccelerationPeriod` of Cast3M and of the Anderson algorithms, 2 for
    /// Steffensen and IronsTuck, unused by the others.
    pub period: usize,
    /// `MethodOrder`: the number of iterations the Anderson algorithms
    /// combine.
    pub order: usize,
    /// The unknowns the last iterations reached, oldest first: the last
    /// three, zero before the first ones, or the last `order` of the step for
    /// the Anderson algorithms.
    iterates: Vec<Vec<f64>>,
    /// Their residuals: the residual of the system for Cast3M, Secant and
    /// FAnderson, the gap between the unknowns the iteration started from
    /// and those it reached for UAnderson, minus the correction for the
    /// others (the same gap, but for the acceleration).
    residuals: Vec<Vec<f64>>,
    /// The unknowns the last three iterations ended with, accelerated.
    accelerated: Vec<Vec<f64>>,
    /// The number of iterations since the last combination of the Anderson
    /// algorithms, up to `period`.
    alternation: usize,
}

impl Acceleration {
    /// The algorithm of this name, with MTest's default parameters: `None`
    /// when MTest has no algorithm of that name.
    pub fn new(name: &str) -> Option<Acceleration> {
        let algorithm = ALGORITHMS.iter().find(|(n, _)| *n == name)?.1;
        let trigger = match algorithm {
            Algorithm::Cast3M => 4,
            Algorithm::Secant
            | Algorithm::Steffensen
            | Algorithm::AlternateDelta2
            | Algorithm::CrossedDelta2 => 3,
            _ => 2,
        };
        Some(Acceleration {
            algorithm,
            trigger,
            period: 2,
            order: 4,
            iterates: Vec::new(),
            residuals: Vec::new(),
            accelerated: Vec::new(),
            alternation: 0,
        })
    }

    /// Sets the parameter `@AccelerationAlgorithmParameter` names, checked
    /// as MTest does.
    pub fn set(&mut self, parameter: &str, value: usize) -> Result<(), String> {
        let anderson = matches!(self.algorithm, Algorithm::FAnderson | Algorithm::UAnderson);
        match parameter {
            "AccelerationTrigger" if !anderson => {
                let minimum = match self.algorithm {
                    Algorithm::Cast3M | Algorithm::Secant | Algorithm::Steffensen => 3,
                    _ => 2,
                };
                if value < minimum {
                    return Err(format!("the acceleration trigger is at least {minimum}"));
                }
                self.trigger = value;
            }
            "AccelerationPeriod" if anderson || self.algorithm == Algorithm::Cast3M => {
                self.period = value;
            }
            "MethodOrder" if anderson => self.order = value,
            _ => {
                return Err(format!(
                    "`{parameter}` is not a parameter of the {:?} acceleration algorithm",
                    self.algorithm
                ))
            }
        }
        Ok(())
    }

    /// Accelerates the unknowns `u` the iteration `iteration` of the step
    /// reached (counted from 1) with the `correction` it subtracted from them
    /// and the `residual` of its system, as MTest does after an iteration
    /// that has not converged; `strain_epsilon` and `stress_epsilon` are the
    /// criteria of convergence, from which the algorithms tell a negligible
    /// value.
    pub fn accelerate(
        &mut self,
        iteration: usize,
        u: &mut [f64],
        correction: &[f64],
        residual: &[f64],
        strain_epsilon: f64,
        stress_epsilon: f64,
    ) {
        use Algorithm::*;
        let anderson = matches!(self.algorithm, FAnderson | UAnderson);
        if anderson && iteration == 1 {
            self.iterates.clear();
            self.residuals.clear();
            self.alternation = self.period;
        } else if !anderson && self.iterates.is_empty() {
            let zero = vec![vec![0.0; u.len()]; 3];
            self.iterates.clone_from(&zero);
            self.residuals.clone_from(&zero);
            self.accelerated = zero;
        }
        let r = match self.algorithm {
            Cast3M | Secant | FAnderson => residual.to_vec(),
            UAnderson => {
                // The unknowns the iteration started from: those the last
                // one ended with, or at the first one, those reached plus the
                // correction.
                let start = match self.accelerated.last() {
                    Some(last) if iteration > 1 => last.clone(),
                    _ => u.iter().zip(correction).map(|(u, d)| u + d).collect(),
                };
                start.iter().zip(&*u).map(|(s, u)| s - u).collect()
            }
            _ => correction.iter().map(|d| -d).collect(),
        };
        let kept = if anderson { self.order } else { 3 };
        for (list, value) in [(&mut self.iterates, u.to_vec()), (&mut self.residuals, r)] {
            list.push(value);
            if list.len() > kept {
                list.remove(0);
            }
        }

        let dot = |a: &[f64], b: &[f64]| a.iter().zip(b).fold(0.0, |s, (x, y)| s + x * y);
        let difference =
            |a: &[f64], b: &[f64]| -> Vec<f64> { a.iter().zip(b).map(|(x, y)| x - y).collect() };
        // The negligible values of the Cast3M and Secant algorithms, from
        // the criterion on the stress, and of the others, from the one on
        // the strain.
        let stress_negligible = 100.0 * stress_epsilon * f64::EPSILON;
        let negligible = 100.0 * strain_epsilon * f64::EPSILON;
        let negligible2 = negligible * negligible;
        let periodic =
            iteration >= self.trigger && (iteration - self.trigger).is_multiple_of(self.period);
        let triggered = iteration >= self.trigger;
        if anderson {
            let n = self.iterates.len();
            let combine = n > 1 && self.alternation == self.period;
            if combine {
                // The weights of the last iterates, whose residuals,
                // combined alike, are the smallest: Gram-Schmidt on their
                // covariances `g`, the newest first, as TFEL's
                // `CovarianceMatrix`.
                let residuals = &self.residuals;
                let g = |i: usize, j: usize| dot(&residuals[n - 1 - i], &residuals[n - 1 - j]);
                let mut a = vec![0.0; n * n];
                let mut norms = vec![0.0; n];
                let degenerate =
                    g(n - 1, n - 1) * (100.0 * LONG_DOUBLE_EPSILON) * (100.0 * LONG_DOUBLE_EPSILON);
                for i in 0..n {
                    for j in 0..i {
                        a[n * i + j] = if norms[j] > 0.0 {
                            let mut v = g(i, j);
                            for k in 0..j {
                                v -= a[n * j + k] * g(i, k);
                            }
                            v / norms[j]
                        } else {
                            0.0
                        };
                    }
                    for j in 0..i {
                        for k in j + 1..i {
                            a[n * i + j] -= a[n * i + k] * a[n * k + j];
                        }
                    }
                    norms[i] = g(i, i);
                    for j in 0..i {
                        norms[i] -= a[n * i + j] * g(i, j);
                    }
                    if norms[i] < degenerate {
                        norms[i] = 0.0;
                    }
                }
                // As TFEL's master branch, the newest iterate alone when its
                // residual is negligible.
                let mut weights = vec![0.0; n];
                if norms[0] > 0.0 {
                    for i in 0..n {
                        if norms[i] > 0.0 {
                            let mut w = 1.0;
                            for j in 0..i {
                                w -= a[n * i + j];
                            }
                            weights[i] = w / norms[i];
                        }
                    }
                    let mut sum = 0.0;
                    for i in 0..n {
                        for j in i + 1..n {
                            weights[i] -= a[n * j + i] * weights[j];
                        }
                        sum += weights[i];
                    }
                    for w in &mut weights {
                        *w /= sum;
                    }
                } else {
                    weights[0] = 1.0;
                }
                for (c, u) in u.iter_mut().enumerate() {
                    let mut v = 0.0;
                    for (j, iterate) in self.iterates.iter().enumerate() {
                        v += iterate[c] * weights[n - 1 - j];
                    }
                    *u = v;
                }
                self.alternation = 1;
            } else if self.alternation < self.period && (self.algorithm == UAnderson || n > 1) {
                // FAnderson counts from its second iteration.
                self.alternation += 1;
            }
        } else {
            let (u0, u1, u2) = (&self.iterates[0], &self.iterates[1], &self.iterates[2]);
            let (r0, r1, r2) = (&self.residuals[0], &self.residuals[1], &self.residuals[2]);
            let du1 = difference(u2, u1);
            let dr1 = difference(r2, r1);
            let dr0 = difference(r1, r0);
            let subtract = |u: &mut [f64], a: f64, v: &[f64]| {
                for (u, v) in u.iter_mut().zip(v) {
                    *u -= a * v;
                }
            };
            // The coefficients (l1, l2) of the differences d1 and d0 whose
            // combination is the closest to b, when d1 and d0 are not almost
            // aligned: `None` when they are.
            let two_differences = |d1: &[f64], d0: &[f64], b: &[f64]| {
                let (n11, n00, n10) = (dot(d1, d1), dot(d0, d0), dot(d1, d0));
                let det = n11 * n00 - n10 * n10;
                ((n10 * n10) / (n11 * n00) < 0.99).then(|| {
                    let (b1, b2) = (dot(d1, b), dot(d0, b));
                    ((n00 * b1 - n10 * b2) / det, (n11 * b2 - n10 * b1) / det)
                })
            };
            match self.algorithm {
                Cast3M if periodic => {
                    let mut d0 = difference(r1, r0);
                    let mut d1 = difference(r2, r0);
                    let norm0 = dot(&d0, &d0).sqrt();
                    if norm0 > stress_negligible {
                        d0.iter_mut().for_each(|v| *v /= norm0);
                        let along = dot(&d1, &d0);
                        d1.iter_mut().zip(&d0).for_each(|(v, n)| *v -= along * n);
                        let norm1 = dot(&d1, &d1).sqrt();
                        if norm1 > 0.1 * along.abs() {
                            d1.iter_mut().for_each(|v| *v /= norm1);
                            let c2 = -dot(r0, &d1) / norm1;
                            let c1 = (-dot(r0, &d0) - along * c2) / norm0;
                            for (i, u) in u.iter_mut().enumerate() {
                                *u = (1.0 - c2 - c1) * u0[i] + c1 * u1[i] + c2 * u2[i];
                            }
                        } else {
                            let c0 = -dot(r0, &d0) / norm0;
                            for (i, u) in u.iter_mut().enumerate() {
                                *u = (1.0 - c0) * u0[i] + c0 * u1[i];
                            }
                        }
                    }
                }
                Secant if triggered => {
                    let norm = dot(&dr1, &dr1);
                    if norm > stress_negligible {
                        subtract(u, dot(r2, &dr1) / norm, &du1);
                    }
                }
                AlternateSecant | CrossedSecant | IronsTuck
                    if triggered && (self.algorithm != IronsTuck || periodic) =>
                {
                    let norm = dot(&dr1, &dr1);
                    if norm > negligible2 {
                        match self.algorithm {
                            AlternateSecant => subtract(u, dot(&dr1, r2) / norm, &du1),
                            CrossedSecant => subtract(u, dot(&du1, &dr1) / norm, r2),
                            _ => subtract(u, dot(r2, &dr1) / norm, r2),
                        }
                    }
                }
                Steffensen if periodic => {
                    let du0 = difference(u1, u0);
                    for (i, u) in u.iter_mut().enumerate() {
                        if du1[i].abs() > negligible && du0[i].abs() > negligible {
                            let (i1, i0) = (1.0 / du1[i], 1.0 / du0[i]);
                            if (i1 - i0).abs() > negligible {
                                *u = u1[i] + 1.0 / (i1 - i0);
                            }
                        }
                    }
                }
                // At the second iteration, the secant step of each family.
                AlternateDelta2 | Alternate2Delta | CrossedDelta2 | Crossed2Delta
                | Crossed2Deltabis
                    if triggered && iteration == 2 =>
                {
                    let norm = dot(&dr1, &dr1);
                    if norm > negligible2 {
                        match self.algorithm {
                            AlternateDelta2 | Alternate2Delta => {
                                subtract(u, dot(&dr1, r2) / norm, &du1)
                            }
                            _ => subtract(u, dot(&du1, &dr1) / norm, r2),
                        }
                    }
                }
                AlternateDelta2 | CrossedDelta2 if triggered => {
                    let d2r = difference(&dr1, &dr0);
                    let norm = dot(&d2r, &d2r);
                    if norm > negligible2 {
                        if self.algorithm == AlternateDelta2 {
                            let d2u = difference(&du1, &difference(u1, u0));
                            subtract(u, dot(&d2r, r2) / norm, &d2u);
                        } else {
                            subtract(u, dot(&du1, &d2r) / norm, &dr1);
                        }
                    }
                }
                Alternate2Delta if triggered => {
                    let du0 = difference(u1, u0);
                    if let Some((l1, l2)) = two_differences(&dr1, &dr0, r2) {
                        for (i, u) in u.iter_mut().enumerate() {
                            *u -= l1 * du1[i] + l2 * du0[i];
                        }
                    } else {
                        let norm = dot(&dr1, &dr1);
                        if norm > negligible2 {
                            subtract(u, dot(&dr1, r2) / norm, &du1);
                        }
                    }
                }
                Crossed2Delta | Crossed2Deltabis if triggered => {
                    // Crossed2Deltabis: instead of the previous difference of
                    // the residuals, the last difference of the unknowns
                    // reached minus that of the unknowns accelerated two and
                    // three iterations before.
                    let (x, before) = (&self.accelerated[1], &self.accelerated[0]);
                    let (d0, v0) = if self.algorithm == Crossed2Delta {
                        (dr0, r1.clone())
                    } else {
                        (difference(&du1, &difference(x, before)), difference(u2, x))
                    };
                    if let Some((l1, l2)) = two_differences(&dr1, &d0, &du1) {
                        for (i, u) in u.iter_mut().enumerate() {
                            *u -= l1 * r2[i] + l2 * v0[i];
                        }
                    } else {
                        let norm = dot(&dr1, &dr1);
                        if norm > negligible2 {
                            subtract(u, dot(&du1, &dr1) / norm, r2);
                        }
                    }
                }
                _ => {}
            }
        }
        self.accelerated.push(u.to_vec());
        if self.accelerated.len() > 3 {
            self.accelerated.remove(0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The number of iterations of the fixed point u = A·u + b of six
    /// unknowns to converge from zero, as in MTest's loop with a stiffness
    /// equal to the identity: each iteration reaches A·u + b, its correction
    /// and residual being u − (A·u + b); `None` after 300 iterations.
    fn iterations(acceleration: Option<&str>) -> Option<usize> {
        let mut acceleration = acceleration.map(|name| Acceleration::new(name).unwrap());
        let mut u = vec![0.0; 6];
        for iteration in 1..=300 {
            let reached: Vec<f64> = (0..6)
                .map(|i| {
                    let mut v = 0.0;
                    for (j, u) in u.iter().enumerate() {
                        let a = if i == j {
                            0.85
                        } else {
                            0.02 * (i as f64 - j as f64)
                        };
                        v += a * u;
                    }
                    v + (i + 1) as f64
                })
                .collect();
            let correction: Vec<f64> = u.iter().zip(&reached).map(|(u, r)| u - r).collect();
            if correction.iter().all(|d| d.abs() < 1e-12) {
                return Some(iteration);
            }
            u = reached;
            if let Some(acceleration) = &mut acceleration {
                acceleration.accelerate(iteration, &mut u, &correction, &correction, 1e-12, 1e-12);
            }
        }
        None
    }

    #[test]
    fn every_algorithm_iterates_as_mtest() {
        assert_eq!(iterations(None), Some(222));
        // The iterations MTest's classes of TFEL's master branch make, on the
        // same loop, compiled without fused multiply-adds: some algorithms do
        // not converge. With them, as MTest is compiled (`-march=native`),
        // Secant needs one more.
        for (name, expected) in [
            ("Cast3M", Some(5)),
            ("Secant", Some(170)),
            ("AlternateSecant", Some(171)),
            ("CrossedSecant", Some(140)),
            ("Steffensen", None),
            ("IronsTuck", Some(171)),
            ("AlternateDelta2", Some(166)),
            ("Alternate2Delta", Some(4)),
            ("CrossedDelta2", Some(218)),
            ("Crossed2Delta", None),
            ("Crossed2Deltabis", None),
            ("FAnderson", Some(5)),
            ("UAnderson", Some(5)),
        ] {
            assert_eq!(iterations(Some(name)), expected, "{name}");
        }
    }

    #[test]
    fn parameters_are_checked_as_in_mtest() {
        let mut secant = Acceleration::new("Secant").unwrap();
        assert_eq!(
            secant.set("AccelerationTrigger", 2),
            Err("the acceleration trigger is at least 3".to_owned())
        );
        assert_eq!(secant.set("AccelerationTrigger", 5), Ok(()));
        assert_eq!(secant.trigger, 5);
        assert!(secant.set("MethodOrder", 5).is_err());
        let mut anderson = Acceleration::new("FAnderson").unwrap();
        assert_eq!(anderson.set("MethodOrder", 6), Ok(()));
        assert_eq!(anderson.set("AccelerationPeriod", 1), Ok(()));
        assert_eq!((anderson.order, anderson.period), (6, 1));
        assert!(Acceleration::new("Aitken").is_none());
    }
}
