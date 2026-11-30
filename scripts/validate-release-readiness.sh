#!/usr/bin/env sh
set -eu

tag="${1:-}"
case "$tag" in *[!v0-9.]*) echo "expected canonical release tag" >&2; exit 2 ;; esac
if [ "$#" != 1 ] || ! printf '%s' "$tag" | grep -Exq 'v(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)'; then
    echo "expected canonical release tag" >&2
    exit 2
fi

version="${tag#v}"
release_notes="release-notes/RELEASE_NOTES_${version}.md"
pentest_report="security/pentest/${tag}.md"

if git rev-parse -q --verify "refs/tags/${tag}" >/dev/null; then
    echo "tag already exists locally: ${tag}" >&2
    exit 1
fi

if [ -e PENTEST.md ] || [ -L PENTEST.md ]; then
    echo "root PENTEST.md is temporary scratch input and must be removed" >&2
    exit 1
fi

if [ ! -s "$release_notes" ] || [ -L "$release_notes" ] || ! git cat-file -e "HEAD:$release_notes"; then
    echo "missing release notes: ${release_notes}" >&2
    exit 1
fi

if [ ! -s "$pentest_report" ] || [ -L "$pentest_report" ]; then
    echo "missing pentest report: ${pentest_report}" >&2
    exit 1
fi

if ! git cat-file -e "HEAD:${pentest_report}" 2>/dev/null; then
    echo "pentest report must be committed in tag candidate: ${pentest_report}" >&2
    exit 1
fi

if [ -n "$(git status --porcelain --untracked-files=normal)" ]; then
    echo "tag candidate must have a clean worktree" >&2
    exit 1
fi
if [ "$(head -n 1 "$pentest_report")" != "# skrifheim $tag Pentest Report" ]; then
    echo "pentest version mismatch" >&2
    exit 1
fi
if [ "$(grep '^Status:' "$pentest_report")" != 'Status: PASS' ]; then
    echo "missing or ambiguous PASS verdict" >&2
    exit 1
fi
grep -Eq '^Reviewed-Commit: [0-9a-f]{40}$' "$pentest_report"
grep -Eq '^Tester: .+' "$pentest_report"
grep -Eq '^Scope: .+' "$pentest_report"
grep -Eq '^Date: [0-9]{4}-[0-9]{2}-[0-9]{2}$' "$pentest_report"

reviewed_commit="$(sed -n 's/^Reviewed-Commit: //p' "$pentest_report")"
if ! git cat-file -e "${reviewed_commit}^{commit}" 2>/dev/null; then
    echo "reviewed commit ${reviewed_commit} was not found" >&2
    exit 1
fi

head_parent="$(git rev-parse HEAD^)"
if [ "$reviewed_commit" != "$head_parent" ]; then
    echo "reviewed commit ${reviewed_commit} does not match first parent ${head_parent}" >&2
    exit 1
fi

# Compare the two trees literally: moving a file is a deletion plus an addition.
# M is valid when a GitHub fix requires refreshing an existing digest.
changes="$(git diff --no-renames --no-relative --no-ext-diff --no-color --ignore-submodules=none --name-status "$reviewed_commit" HEAD --)"
tab="$(printf '\t')"
case "$changes" in
    "A${tab}${pentest_report}"|"M${tab}${pentest_report}") ;;
    *)
        echo "release report commit may only add or modify ${pentest_report}" >&2
        exit 1
        ;;
esac
