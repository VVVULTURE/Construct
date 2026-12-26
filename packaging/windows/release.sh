#!/usr/bin/env bash
# Builds the Windows installer and the portable zip on this computer, checks them, and publishes them as a release.
# GitHub then tests that commit on Windows and Linux and adds the Linux packages (.github/workflows/build.yml).
#
#   packaging/windows/release.sh build 253            into dist/0.1.0.253, from the commit that is checked out
#   packaging/windows/release.sh publish 253 [NOTES]  what was built and checked; its commit has to be on main at GitHub
#
# Needs Git Bash, Rust, Inno Setup 6 and, to publish, gh. JOBS sets how many are compiled at once.
set -euo pipefail
cd "$(dirname "$0")/../.."
what=${1:?build or publish}; number=${2:?the number of the build}
[[ $number =~ ^[0-9]+$ ]] || { echo "the number of the build is a number"; exit 2; }
base=$(sed -n '/^\[workspace.package\]/,/^\[/s/^version *= *"\(.*\)"/\1/p' Cargo.toml)
[ -n "$base" ] || { echo "no version in Cargo.toml"; exit 2; }
v=$base.$number; out=dist/$v; repo=VVVULTURE/Construct
setup=Construct-$v-windows-x64-setup.exe; zip=Construct-$v-windows-x64-portable.zip

case $what in
build)
    [ -z "$(git status --porcelain --untracked-files=no)" ] || { echo "there are changes that are not committed"; exit 1; }
    [ ! -e "$out" ] || { echo "$out is there already"; exit 1; }
    commit=$(git rev-parse HEAD)
    here=$(cygpath -w "$PWD"); home=$(cygpath -w "$USERPROFILE"); target=$here\\target\\ship
    # the crates may be kept elsewhere than in the user's folder
    crates=$(cygpath -w "${CARGO_HOME:-$USERPROFILE/.cargo}")
    # RUSTFLAGS takes the place of what .cargo/config.toml says, so Control Flow Guard is asked for again. Where it was
    # built is nobody's business: no path of this computer stays in the programs (looked for below).
    export RUSTFLAGS="-C control-flow-guard -C link-arg=/PDBALTPATH:%_PDB% --remap-path-prefix=$home=home --remap-path-prefix=$crates=cargo --remap-path-prefix=$home\\.rustup=rustup --remap-path-prefix=$here=construct"
    export CONSTRUCT_BUILD=$number CARGO_INCREMENTAL=0
    cargo build --release --locked -j "${JOBS:-6}" -p construct-app -p construct-cli --target-dir "$target"
    [ "$(git rev-parse HEAD)" = "$commit" ] && [ -z "$(git status --porcelain --untracked-files=no)" ] || { echo "the sources changed meanwhile"; exit 1; }
    bin=$(cygpath -u "$target")/release
    for f in construct-app.exe construct.exe; do
        for p in "$home" "${home//\\//}" "$here" "${here//\\//}" "$crates" "${crates//\\//}"; do
            for text in "$p" "$(printf %s "$p" | sed 's/./&\x01/g')"; do
                if tr '\0' '\001' < "$bin/$f" | grep -aqiF -- "$text"; then echo "$f tells where it was built"; exit 1; fi
            done
        done
    done
    [[ $("$bin/construct.exe" --version) == *"$v"* ]] || { echo "the program does not say that it is $v"; exit 1; }
    mkdir -p "$out/portable"
    iscc=$(cygpath -u "${LOCALAPPDATA:-}")/Programs/Inno\ Setup\ 6/ISCC.exe
    [ -e "$iscc" ] || iscc="/c/Program Files (x86)/Inno Setup 6/ISCC.exe"
    MSYS2_ARG_CONV_EXCL='*' "$iscc" /Qp "/DAppVersion=$v" "/DSourceDir=$(cygpath -w "$bin")" "/O$(cygpath -w "$PWD/$out")" "$here\\packaging\\windows\\construct.iss"
    cp "$bin/construct-app.exe" "$bin/construct.exe" LICENSE README.md "$out/portable/"
    powershell -NoProfile -Command "Compress-Archive -Path '$(cygpath -w "$out/portable")\\*' -DestinationPath '$(cygpath -w "$out")\\$zip'"
    # the packed program makes a design and finds it sound
    t="$out/trial.construct"
    "$out/portable/construct.exe" new "$t"; "$out/portable/construct.exe" run "$t" examples/bracket.json; "$out/portable/construct.exe" check "$t"
    rm "$t"
    (cd "$out" && sha256sum "$setup" "$zip" > SHA256SUMS)
    echo "$commit" > "$out/COMMIT"
    cat "$out/SHA256SUMS"
    ;;
publish)
    commit=$(cat "$out/COMMIT")
    (cd "$out" && sha256sum -c SHA256SUMS)
    git fetch -q origin main
    git merge-base --is-ancestor "$commit" origin/main || { echo "$commit is not on main at GitHub"; exit 1; }
    { [ -z "${3:-}" ] || { cat "$3"; echo; }
      echo "Windows 11: download \`$setup\` and run it (or the portable zip)."
      echo "Linux: the packages are added as soon as this version is tested there, an hour or two after the release."
      echo "Built from $commit. Construct is early: see FEATURE_STATUS.md for what works."; } > "$out/NOTES.md"
    gh release create "v$v" "$out/$setup" "$out/$zip" -R $repo --target "$commit" --title "Construct $v" --notes-file "$out/NOTES.md" --latest
    ;;
*) echo "build or publish"; exit 2 ;;
esac
