#!/usr/bin/env bash
# Provides GSD's `gsd-tools` for the conformance tests, which fail by design without it (a bare CI
# runner has no GSD); CI and `pre-tag-check.sh --container` both call this.
# Never touches an existing gsd-core there, not even a broken one: it may be a real install.
# Usage: ./scripts/install-conformance-oracle.sh
set -euo pipefail

PROG="${0##*/}"

RULE="================================================================================"
THIN="--------------------------------------------------------------------------------"

# From the script's own location, never cwd: CI and the container start elsewhere.
SCRIPT_DIR=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)
REPO_ROOT=$(cd -- "$SCRIPT_DIR/.." && pwd)

VERSION_FILE="$REPO_ROOT/src/state_reader/config_json.rs"
VERSION_CONST="GSD_CORE_SYNCED_VERSION"
PACKAGE="@opengsd/gsd-core"

NPM_PREFIX="$HOME/.npm-global"

# Same rule as `InstallRoots::claude_home`: the override counts only if non-blank and, after `~`
# expansion, absolute (`~user/...` stays literal).
CLAUDE_DIR="$HOME/.claude"
CLAUDE_DIR_SOURCE="default"
claude_config_dir="${CLAUDE_CONFIG_DIR:-}"
if [ -n "${claude_config_dir//[[:space:]]/}" ]; then
	claude_config_expanded="$claude_config_dir"
	# Quote the tilde in patterns, or bash expands it there.
	case "$claude_config_dir" in
	"~") claude_config_expanded="$HOME" ;;
	"~/"*) claude_config_expanded="$HOME/${claude_config_dir#"~/"}" ;;
	esac
	case "$claude_config_expanded" in
	/*)
		CLAUDE_DIR="$claude_config_expanded"
		CLAUDE_DIR_SOURCE="CLAUDE_CONFIG_DIR"
		;;
	*)
		CLAUDE_DIR_SOURCE="default; ignored CLAUDE_CONFIG_DIR='$claude_config_dir' (not absolute)"
		;;
	esac
fi
ORACLE_DIR="$CLAUDE_DIR/gsd-core"
ORACLE_SHIM="$ORACLE_DIR/bin/gsd-tools.cjs"

# Same verb as `ORACLE_VERB` in tests/driver_router_conformance.rs, so a green probe means a green
# test.
ORACLE_VERB="init.manager"

hard_error() {
	echo "$RULE" >&2
	echo "HARD ERROR: $1" >&2
	shift
	for line in "$@"; do
		echo "$line" >&2
	done
	echo "$RULE" >&2
	exit 1
}

# The version is read from the source so it cannot go stale; match the declaration line only, doc
# comments name the constant too.
if [ ! -f "$VERSION_FILE" ]; then
	hard_error \
		"$VERSION_FILE does not exist." \
		"This script installs the EXACT GSD version that file's $VERSION_CONST" \
		"records. Without it there is no version to pin, and pinning is not" \
		"optional here: this runs in the job that holds the crates.io token."
fi

VERSION_DECL=$(grep -E "^[[:space:]]*pub const[[:space:]]+${VERSION_CONST}[[:space:]]*:[[:space:]]*&str[[:space:]]*=" "$VERSION_FILE" | head -1 || true)
GSD_VERSION=""
if [ -n "$VERSION_DECL" ]; then
	GSD_VERSION=$(printf '%s\n' "$VERSION_DECL" | sed -E 's/.*"(.*)".*/\1/')
	# sed leaves a non-matching line untouched; treat that as "no literal".
	if [ "$GSD_VERSION" = "$VERSION_DECL" ]; then
		GSD_VERSION=""
	fi
fi

if [ -z "$GSD_VERSION" ]; then
	if [ -z "$VERSION_DECL" ]; then
		hard_error \
			"could not extract $VERSION_CONST from $VERSION_FILE." \
			"Reason: no matching 'pub const ... : &str = ...' declaration line found." \
			"This script refuses to guess a version, and refuses to install an" \
			"unpinned one. Fix the declaration, or this script's matcher."
	fi
	hard_error \
		"could not extract $VERSION_CONST from $VERSION_FILE." \
		"Reason: the declaration line carries no quoted literal:" \
		"  $VERSION_DECL" \
		"This script refuses to guess a version, and refuses to install an" \
		"unpinned one. Fix the declaration, or this script's matcher."
fi

for tool in node npm; do
	if ! command -v "$tool" >/dev/null 2>&1; then
		hard_error \
			"\`$tool\` is not on PATH." \
			"The oracle is a Node program installed from npm. The publish job must" \
			"install Node (actions/setup-node) BEFORE calling this script, and the" \
			"container image must carry it." \
			"See scripts/pre-tag-check.Dockerfile for the version the runner has."
	fi
done

echo "$RULE"
echo "=== $PROG — provisioning the GSD conformance oracle ==="
echo "$THIN"
echo "  repo root        : $REPO_ROOT"
echo "  pinned version   : $PACKAGE@$GSD_VERSION"
echo "    from $VERSION_CONST in src/state_reader/config_json.rs"
echo "  claude dir       : $CLAUDE_DIR ($CLAUDE_DIR_SOURCE)"
echo "  oracle path      : $ORACLE_DIR"
echo "$RULE"
echo

# Runs after installing, and instead of it when something is there; its verdict is the exit status,
# or an unusable oracle would pass unnoticed.
verify_oracle() {
	if [ ! -f "$ORACLE_SHIM" ]; then
		echo "  probe: FAILED — $ORACLE_SHIM is not a file." >&2
		return 1
	fi

	local fixture
	fixture=$(mktemp -d "${TMPDIR:-/tmp}/gsd-oracle-probe.XXXXXXXX")
	# shellcheck disable=SC2064 # expand $fixture now, deliberately.
	trap "rm -rf '$fixture'" RETURN

	mkdir -p "$fixture/.planning/phases"
	cat >"$fixture/.planning/ROADMAP.md" <<'ROADMAP'
# Roadmap

## Phases

- [ ] **Phase 01: Alpha** - the phase both routers are asked about

### Phase 01: Alpha

**Goal**: exercise the rule table
**Depends on**: Nothing
ROADMAP
	cat >"$fixture/.planning/STATE.md" <<'STATE'
---
status: in_progress
---

# State
STATE

	local out err rc
	out=$(mktemp "${TMPDIR:-/tmp}/gsd-oracle-out.XXXXXXXX")
	err=$(mktemp "${TMPDIR:-/tmp}/gsd-oracle-err.XXXXXXXX")
	rc=0
	# Not `--version`: not a valid flag on this tool, it exits non-zero.
	(cd "$fixture" && node "$ORACLE_SHIM" query "$ORACLE_VERB") >"$out" 2>"$err" || rc=$?

	if [ "$rc" -ne 0 ]; then
		echo "  probe: FAILED — the oracle exited $rc." >&2
		echo "    command : node $ORACLE_SHIM query $ORACLE_VERB" >&2
		echo "    cwd     : $fixture (a skeleton() lookalike)" >&2
		echo "    stdout  : $(head -c 200 "$out")" >&2
		echo "    stderr  : $(head -c 200 "$err")" >&2
		rm -f "$out" "$err"
		return 1
	fi

	if ! node -e 'let s="";process.stdin.on("data",d=>s+=d).on("end",()=>{JSON.parse(s)})' <"$out"; then
		echo "  probe: FAILED — the oracle exited 0 but its stdout is not JSON." >&2
		echo "    stdout  : $(head -c 200 "$out")" >&2
		echo "    stderr  : $(head -c 200 "$err")" >&2
		rm -f "$out" "$err"
		return 1
	fi

	rm -f "$out" "$err"
	echo "  probe: OK — \`query $ORACLE_VERB\` exited 0 and returned JSON."
	return 0
}

# Advisory only: a developer's GSD may run ahead of the synced version. The npm package's inner
# gsd-core/ has no VERSION file; package.json one level up names it.
version_advisory() {
	local resolved found="" candidate
	resolved=$(cd -- "$ORACLE_DIR" 2>/dev/null && pwd -P) || return 0
	found=$(tr -d '[:space:]' 2>/dev/null <"$resolved/VERSION" || true)
	for candidate in "$resolved/package.json" "$resolved/../package.json"; do
		[ -z "$found" ] || break
		if [ -f "$candidate" ]; then
			found=$(node -e 'try{process.stdout.write(String(require(process.argv[1]).version||""))}catch(e){}' "$candidate" 2>/dev/null || true)
		fi
	done

	if [ -z "$found" ]; then
		echo "  installed version: unknown (neither a VERSION file nor a package.json names one)"
		return 0
	fi

	echo "  installed version: $found"
	if [ "$found" != "$GSD_VERSION" ]; then
		echo "$THIN"
		echo "  ADVISORY: the pre-existing install and the synced constant DISAGREE."
		echo "  ADVISORY:   installed        : $found"
		echo "  ADVISORY:   synced constant  : $GSD_VERSION ($VERSION_CONST)"
		echo "  ADVISORY: this is NOT a failure. A developer install legitimately runs"
		echo "  ADVISORY: ahead of the constant. CI installs the pinned version, so what"
		echo "  ADVISORY: this run proved is that the oracle answers — not that it is"
		echo "  ADVISORY: the same build CI will use."
		echo "$THIN"
	fi
	return 0
}

ACTION=""

if [ -e "$ORACLE_DIR" ] || [ -L "$ORACLE_DIR" ]; then
	# Verify only, never modify.
	ACTION="already present (left untouched)"
	echo ">>> $ORACLE_DIR already exists — installing NOTHING."
	echo "    This script never repairs, moves, backs up or overwrites an existing"
	echo "    GSD install. It only checks that it answers."
	echo
	if ! verify_oracle; then
		echo >&2
		echo "$RULE" >&2
		echo "HARD ERROR: $ORACLE_DIR exists but the oracle does not answer." >&2
		echo "Nothing was changed — deliberately. Removing or repairing an existing" >&2
		echo "GSD install is the operator's call, not this script's." >&2
		echo "Fix it, or remove $ORACLE_DIR and re-run this script to get a pinned" >&2
		echo "$PACKAGE@$GSD_VERSION installed in its place." >&2
		echo "$RULE" >&2
		exit 1
	fi
	version_advisory
else
	ACTION="installed $PACKAGE@$GSD_VERSION"
	echo ">>> No oracle at $ORACLE_DIR — installing."
	echo
	# Exact version, never a range or @latest: this job holds the crates.io publishing token.
	npm install -g --prefix "$NPM_PREFIX" "$PACKAGE@$GSD_VERSION"
	mkdir -p "$CLAUDE_DIR"
	# Link the package's inner gsd-core/ so bin/gsd-tools.cjs sits at the first path the test probes;
	# no PATH change, which would not survive a CI `run:` step.
	ln -s "$NPM_PREFIX/lib/node_modules/$PACKAGE/gsd-core" "$ORACLE_DIR"
	echo
	if ! verify_oracle; then
		echo >&2
		echo "$RULE" >&2
		echo "HARD ERROR: the install completed but the oracle does not answer." >&2
		echo "Reporting success here would hand the fail-open shape straight back to" >&2
		echo "tests/driver_router_conformance.rs, which is the failure this script" >&2
		echo "exists to close. Exiting non-zero instead." >&2
		echo "$RULE" >&2
		exit 1
	fi
fi

echo
echo "$RULE"
echo "=== ORACLE READY ==="
echo "$THIN"
echo "  action     : $ACTION"
echo "  oracle     : $ORACLE_SHIM"
echo "  probe      : PASS (\`query $ORACLE_VERB\` returned JSON)"
echo "$THIN"
echo "  tests/driver_router_conformance.rs can now do real work. It still FAILS if"
echo "  the rule table and GSD's router disagree — providing the oracle is not the"
echo "  same as switching the check off, and nothing here sets its opt-out."
echo "$RULE"
