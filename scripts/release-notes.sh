#!/usr/bin/env bash
# Prints the notes for a release, e.g. `scripts/release-notes.sh v0.7.0`.
#
# Those are release-notes/<tag>.md, if it exists. Otherwise it is a list of
# the features and fixes since the release before it, going by the commits.
# For a tag that doesn't exist yet, that is everything up to now.
set -euo pipefail
cd "$(dirname "$0")/.."

tag=$1
notes="release-notes/$tag.md"
if [ -f "$notes" ]; then
    cat "$notes"
    exit
fi

end=$tag
git rev-parse --quiet --verify "refs/tags/$tag" >/dev/null || end=HEAD
previous=$(git describe --tags --abbrev=0 "$end^")

# Prints the commits of one type under a heading, unless there are none.
list() {
    local heading=$1 type=$2 changes
    changes=$(git log --reverse --format=%s "$previous..$end" |
        sed -nE "s/^$type(\([^)]*\))?!?: /- /p")
    if [ -n "$changes" ]; then
        printf '## %s\n\n%s\n\n' "$heading" "$changes"
    fi
}

list New feat
list Fixed fix
