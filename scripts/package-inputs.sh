#!/usr/bin/env bash
# Compare the PR merge tree with its base. Keep the required matrix jobs
# visible even when the package would be identical. Unknown inputs build.
set -eu
case "$1" in
  docker|rpm) package=$1 ;;
  *) exit 2 ;;
esac
build=true
if [[ ${GITHUB_EVENT_NAME:-} == pull_request ]]; then
  if [[ $(git rev-parse HEAD^1) == "$BASE_SHA" ]]; then
    changes=$(mktemp)
    trap 'rm -f "$changes"' EXIT
    # Count both ends of a rename, including files moved out of the build.
    git diff --no-renames --name-only -z "$BASE_SHA" HEAD > "$changes"
    if [[ -s $changes ]]; then build=false; fi
    while IFS= read -r -d '' file; do
      case "$file" in
        docs/*|studio/*|.github/WORKFLOWS.md) ;;
        Dockerfile|.dockerignore|.github/workflows/docker.yml)
          [[ $package == rpm ]] || { build=true; break; } ;;
        packaging/rpm/*|scripts/make-rpm-sources.sh|.github/workflows/rpm.yml)
          [[ $package == docker ]] || { build=true; break; } ;;
        *) build=true; break ;;
      esac
    done < "$changes"
  fi
fi
echo "build=$build"
