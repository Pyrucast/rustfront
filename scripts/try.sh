#!/usr/bin/env bash
# Try rustfront on the test behaviours, then compare mtest-rs with MTest on
# the cases of mtest-rs/cases. Needs mfront, mtest and tfel-config (TFEL 5.1.0
# or later), cargo and python3 in the PATH. Everything is written in
# target/try.
set -euo pipefail

root=$(cd "$(dirname "$0")/.." && pwd)
work="$root/target/try"

missing=0
for tool in mfront mtest tfel-config cargo python3; do
    if ! command -v "$tool" > /dev/null; then
        echo "missing: $tool"
        missing=1
    fi
done
if [ "$missing" = 1 ]; then
    cat << 'EOF'
mfront, mtest and tfel-config come with TFEL. When TFEL is installed in ~/.local/tfel-5.1.0:
  export PATH="$HOME/.local/tfel-5.1.0/bin:$PATH"
  export LD_LIBRARY_PATH="$HOME/.local/tfel-5.1.0/lib${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
EOF
    exit 1
fi

rm -rf "$work"
mkdir -p "$work"
cd "$work"
# The files of reference values the cases read, from the directory where they
# run.
cp "$root"/mtest-rs/cases/*.ref .

echo "== Compiling the test behaviours with mfront"
if ! mfront --obuild --interface=generic "$root"/rustfront/tests/behaviours/*.mfront > mfront.log 2>&1; then
    cat mfront.log
    exit 1
fi

echo "== The minimal example"
cargo run --quiet --manifest-path "$root/Cargo.toml" -p rustfront --example minimal -- "$work/src/libBehaviour.so"

echo "== Building mtest-rs"
cargo build --quiet --release --manifest-path "$root/Cargo.toml" -p mtest-rs
mtest_rs="${CARGO_TARGET_DIR:-$root/target}/release/mtest-rs"

# mtest-rs does not copy MTest's mistakes: each case MTest gets wrong is
# compared with MTest's results on the same test written otherwise.
# - With @CompareToNumericalTangentOperator, MTest solves with the tangent
#   operator of its last perturbed integration, not the one of the iterate,
#   which changes its results: norton-numerical-tangent is compared with its
#   results on norton-creep, the same test without the comparison.
# The MTest of TFEL 5.1 and before has two more, in finite strain, both
# fixed in TFEL 5.2:
# - it assembles the residual with the diagonal of the stress in the rows of
#   the shear. With imposed shear components, it gives the same results as
#   mtest-rs in one more iteration: the iterations of the finite strain cases
#   are not compared. It cannot solve a free shear component: svk-free-shear
#   is compared with its results on svk-tension, the same test with the shear
#   imposed;
# - for an orthotropic behaviour computing a Piola-Kirchhoff stress, it
#   converts that stress to the Cauchy one with the deformation gradient of
#   the global frame: orthotropic-svk-pk1 is compared with its results on
#   orthotropic-svk, the same test with the Cauchy stress.
# And one in @RotationMatrix<Euler>, fixed in TFEL 5.2: it applies the inverse
# rotation. orthotropic-euler and orthotropic-euler-inverse, whose rotations
# are the inverse of each other, are each compared with its results on the
# other.
tfel_version=$(tfel-config --version | awk '{print $2}')
declare -A mtest_reference=([norton-numerical-tangent]=norton-creep)
old_mtest=false
if [ "$(printf '%s\n' "$tfel_version" 5.2 | sort -V | head -n 1)" != 5.2 ]; then
    old_mtest=true
    mtest_reference+=([svk-free-shear]=svk-tension [orthotropic-svk-pk1]=orthotropic-svk
        [orthotropic-euler]=orthotropic-euler-inverse [orthotropic-euler-inverse]=orthotropic-euler)
fi

# MTest's other acceleration algorithms, on the case of the Cast3M one, with
# their default parameters. Not the Anderson ones: the residuals of this
# uniaxial test are aligned, and their weights are then decided by the
# round-off, which MTest, compiled with fused multiply-adds, does not share;
# the tests of mtest-rs/src/acceleration.rs compare them with MTest's.
mkdir accelerations
for algorithm in Secant AlternateSecant CrossedSecant Steffensen IronsTuck AlternateDelta2 \
    Alternate2Delta CrossedDelta2 Crossed2Delta Crossed2Deltabis; do
    sed -e "s/'Cast3M'/'$algorithm'/" -e '/AccelerationTrigger/d' \
        "$root/mtest-rs/cases/norton-elastic-stiffness.mtest" > "accelerations/norton-$algorithm.mtest"
    grep -q "'$algorithm'" "accelerations/norton-$algorithm.mtest"
done

failed=()
for case in "$root"/mtest-rs/cases/*.mtest accelerations/*.mtest; do
    name=$(basename "$case" .mtest)
    echo
    echo "== $name: MTest, then mtest-rs"
    reference=$case
    if [ -n "${mtest_reference[$name]:-}" ]; then
        reference="$root/mtest-rs/cases/${mtest_reference[$name]}.mtest"
        echo "MTest $tfel_version gets this case wrong: compared with its results on ${mtest_reference[$name]}"
    fi
    cp "$reference" "$name.mtest"
    # Both fail when a check of @Test fails.
    if ! mtest --xml-output "$name.mtest" > "$name.mtest.log" 2>&1; then
        echo "mtest failed, see $work/$name.mtest.log"
        failed+=("$name")
        continue
    fi
    mv "$name.xml" "$name-mtest.xml"
    if ! "$mtest_rs" --xml-output "$case" --output "$name-rs.res" > "$name.mtest-rs.log" 2>&1; then
        echo "mtest-rs failed, see $work/$name.mtest-rs.log"
        failed+=("$name")
        continue
    fi
    if ! python3 "$root/scripts/compare.py" "$name.res" "$name-rs.res"; then
        failed+=("$name")
        continue
    fi
    # The same JUnit reports, but for the time each test took.
    if ! diff <(sed 's/ time="[^"]*"//' "$name-mtest.xml") <(sed 's/ time="[^"]*"//' "$name.xml"); then
        echo "the reports of MTest ($name-mtest.xml) and mtest-rs ($name.xml) differ"
        failed+=("$name")
        continue
    fi
    # Both follow the same algorithm: the same number of Newton iterations at
    # every step, and none at all for a point-wise model (grep then finds
    # nothing, which must not stop the script). MTest writes "after one
    # iteration" when the first one converges, after a prediction.
    mtest_iterations=$({ grep -oE 'after ([0-9]+ iterations|one iteration)' "$name.mtest.log" || true; } \
        | awk '{print ($2 == "one" ? 1 : $2)}' | xargs)
    rs_iterations=$({ grep -o ': [0-9]* iteration' "$name.mtest-rs.log" || true; } | awk '{print $2}' | xargs)
    if [ "$mtest_iterations" = "$rs_iterations" ]; then
        echo "same iterations at every step: ${rs_iterations:-none, nothing to solve}"
    elif $old_mtest && grep -q '@ImposedDeformationGradient' "$case"; then
        echo "iterations not compared, MTest $tfel_version assembles a finite strain residual of its own:"
        echo "  MTest $mtest_iterations, mtest-rs $rs_iterations"
    else
        echo "iterations differ: MTest $mtest_iterations, mtest-rs $rs_iterations"
        failed+=("$name")
    fi
done

echo
echo "== A check of @Test that fails: MTest and mtest-rs fail alike"
sed "s/'YoungModulus\*1e-3\*t'/'1.01*YoungModulus*1e-3*t'/" \
    "$root/mtest-rs/cases/elasticity-tension.mtest" > failing-check.mtest
grep -q "'1.01\*YoungModulus" failing-check.mtest
mtest --xml-output failing-check.mtest > failing-check.mtest.log 2>&1 && mtest_status=0 || mtest_status=$?
mv failing-check.xml failing-check-mtest.xml
"$mtest_rs" --xml-output failing-check.mtest --output failing-check-rs.res \
    > failing-check.mtest-rs.log 2>&1 && rs_status=0 || rs_status=$?
if [ "$mtest_status" != 1 ] || [ "$rs_status" != 1 ]; then
    echo "exit codes: MTest $mtest_status, mtest-rs $rs_status, both expected to be 1"
    failed+=(failing-check)
elif ! diff <(sed 's/ time="[^"]*"//' failing-check-mtest.xml) <(sed 's/ time="[^"]*"//' failing-check.xml); then
    echo "the reports of MTest and mtest-rs differ"
    failed+=(failing-check)
else
    echo "both fail, with the same report"
fi

echo
if [ "${#failed[@]}" = 0 ]; then
    echo "All the cases agree with MTest. Results in $work."
else
    echo "Cases that differ from MTest: ${failed[*]}. Results in $work."
    exit 1
fi
