#!/usr/bin/env bash
# Exercise the same two-parent checkout that Actions builds for a PR.
set -euo pipefail
script=$(cd "$(dirname "$0")" && pwd)/package-inputs.sh
# The dependency layer must be a complete Cargo workspace before Docker
# copies the real sources. A missing manifest breaks both architectures.
root=$(cd "$(dirname "$script")/.." && pwd)
while read -r member; do
    grep -Fqx "COPY $member/Cargo.toml ./$member/Cargo.toml" "$root/Dockerfile" &&
        grep -Fq "> $member/src/lib.rs " "$root/Dockerfile" || {
        echo "Docker dependency layer is missing the manifest or stub for $member" >&2
        exit 1
    }
done < <(sed -n '/^members = \[/,/^\]/s/^[[:space:]]*"\(crates\/[^"]*\)",.*/\1/p' "$root/Cargo.toml")

repo=$(mktemp -d)
trap 'rm -rf "$repo"' EXIT
cd "$repo"
git init -q
git config user.email test@example.org
git config user.name Test
git config commit.gpgsign false
mkdir src
echo app > src/main.rs
git add .
git commit -qm base
export GITHUB_EVENT_NAME=pull_request
BASE_SHA=$(git rev-parse HEAD)
export BASE_SHA
head=$(git commit-tree HEAD^{tree} -p HEAD -m head)

check() {
    git add -A
    git reset -q "$(git commit-tree "$(git write-tree)" -p "$BASE_SHA" -p "$head" -m merge)"
    for package in docker rpm; do
        expected=$1
        shift
        actual=$(bash "$script" "$package")
        if [[ $actual != "build=$expected" ]]; then
            echo "$package expected $expected, got $actual" >&2
            exit 1
        fi
    done
    git reset --hard -q "$BASE_SHA"
}

mkdir -p docs studio/app packaging/rpm
touch docs/guide.md studio/app/main.rs
check false false
mkdir -p docs
touch docs/guide.md Dockerfile
check true false
mkdir -p packaging/rpm
touch packaging/rpm/psf-guard.spec
check false true
mkdir -p docs
mv src/main.rs docs/
check true true
mkdir -p docs
touch docs/guide.md unknown
check true true
mkdir -p docs
touch docs/guide.md
GITHUB_EVENT_NAME=push check true true
check true true
