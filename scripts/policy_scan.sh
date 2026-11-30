# Shared by source policy checks. Only exit status 1 means no matches.
command -v rg >/dev/null 2>&1 || {
    echo "ripgrep (rg) is required for policy checks" >&2
    exit 2
}
policy_matches() {
    if rg "$@"; then
        return 0
    else
        status=$?
        [ "$status" -eq 1 ] && return 1
        echo "ripgrep policy scan failed (status $status)" >&2
        exit "$status"
    fi
}
