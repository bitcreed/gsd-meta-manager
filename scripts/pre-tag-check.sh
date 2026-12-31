#!/usr/bin/env bash
# Local dry run of .github/workflows/release.yml before the `v*` tag exists; the workflow wins on
# any disagreement. The tag check runs first (cheap), unlike CI. --container reruns the gates on an
# ubuntu-24.04 lookalike, as a bare local pass cannot certify the publish job.
# Env: PRE_TAG_CONTAINER_RUNTIME forces a runtime; PRE_TAG_CONTAINER_CACHE_MAX_GB caps each cache
# volume (default 20, 0 wipes); PRE_TAG_CONTAINER_CLEAN=1 equals --clean.
# Deletes only its own labeled or exactly named images and volumes, never the builder cache,
# gsdmm-target or gsdmm-cargo.
# Usage: ./scripts/pre-tag-check.sh [--container] [--clean] [vX.Y.Z]

# No `set -e`: every gate must run and report. No `pipefail`: `head -1`'s SIGPIPE would read as
# failure.
set -u

PROG="${0##*/}"

usage() {
	cat <<'USAGE'
Usage: ./scripts/pre-tag-check.sh [--container] [--clean] [TAG]

Runs, locally, the gates that .github/workflows/release.yml runs on a tag push.

Gates (run order):
  1  tag / Cargo.toml version   hard-stops on disagreement
  2  MSRV check                 cargo check on the declared rust-version floor, and
                                release.yml's msrv job must install that floor. A
                                bare run without the floor's toolchain is SKIPPED;
                                inside --container that is FAILED.
  3  cargo build --release --locked
  4  cargo test --locked --no-fail-fast
  5  cargo clippy --locked --all-targets -- -D warnings
  6  cargo package --locked     builds and verifies the packaged .crate the way
                                the publish job's `cargo publish --locked` does
                                before uploading. It never publishes and needs no
                                token.
  7  cross-target check+clippy  runs release.yml's cross-target-check job for
                                every target its matrix lists: `cargo check
                                --locked --target T <check_args>` and, when the
                                entry says clippy: true, `cargo clippy --locked
                                --target T --all-targets -- -D warnings`. The
                                target list is READ from release.yml at run time
                                (never copied here), and the gate refuses
                                (FAILED) a matrix or job it cannot model. A bare
                                run needs each target installed with rustup
                                (`rustup target add T`); a missing one is
                                SKIPPED, never installed for you. Inside
                                --container a missing target is FAILED, because
                                the image is built with exactly that list.

  TAG          optional, e.g. v1.7.1. When given, gate 1 asserts it matches the
               Cargo.toml version and hard-stops on disagreement. When omitted,
               gate 1 just reports the crate version and is marked SKIPPED.

  --container  run the gates inside an ubuntu-24.04 lookalike built from
               scripts/pre-tag-check.Dockerfile, after provisioning the GSD
               conformance oracle in there with the same
               scripts/install-conformance-oracle.sh the publish job calls.
               A green container run certifies the publish job in a way a bare
               local run cannot. Composes with TAG, in either order.

               If no container runtime is usable this FAILS LOUDLY and exits
               non-zero. There is deliberately NO fallback to a local run.

  --clean      remove the container storage this script created: the volumes
               gsdmm-pretag-target and gsdmm-pretag-cargo-home (by exact name)
               and every image in the gsdmm-pre-tag-check repository or carrying
               the label gsdmm.pre-tag-check=1. Equivalent to
               PRE_TAG_CONTAINER_CLEAN=1. On its own it exits 0 without running
               any gate (and takes no TAG). With --container it cleans first and
               then performs a COLD run. It never touches anything this script
               did not create.

Environment:
  PRE_TAG_CONTAINER_RUNTIME   force a runtime instead of probing docker,
                              then podman.
  PRE_TAG_CONTAINER_CACHE_MAX_GB
                              cap on EACH cache volume, in decimal GB. Default
                              20. Whole numbers only; 0 wipes both volumes on
                              every --container run. A volume over the cap is
                              wiped before the run, so that run is cold.
  PRE_TAG_CONTAINER_CLEAN     1 is equivalent to --clean (0, empty or unset is
                              off).
  CARGO_NET_OFFLINE           cargo's own variable, bare runs only: set true to
                              run gate 6 offline on a warm cache. Gate 6 has no
                              --offline flag and no offline fallback.

Exit status: 0 when no gate FAILED, 1 when any gate FAILED, 2 on bad usage.
             A --container run stopped by a signal stops its container and exits
             129 (SIGHUP), 130 (SIGINT, Ctrl-C) or 143 (SIGTERM).
USAGE
}

TAG_ARG=""
HAVE_TAG=0
CONTAINER=0
CLEAN=0
for arg in "$@"; do
	case "$arg" in
	-h | --help)
		usage
		exit 0
		;;
	--container)
		CONTAINER=1
		;;
	--clean)
		CLEAN=1
		;;
	-*)
		echo "$PROG: unknown option: $arg" >&2
		usage >&2
		exit 2
		;;
	*)
		if [ "$HAVE_TAG" -eq 1 ]; then
			echo "$PROG: too many arguments (expected at most one tag, got a second: $arg)" >&2
			usage >&2
			exit 2
		fi
		TAG_ARG="$arg"
		HAVE_TAG=1
		;;
	esac
done

case "${PRE_TAG_CONTAINER_CLEAN:-0}" in
0) ;;
1) CLEAN=1 ;;
*)
	echo "$PROG: PRE_TAG_CONTAINER_CLEAN must be 0 or 1, got: '${PRE_TAG_CONTAINER_CLEAN}'" >&2
	usage >&2
	exit 2
	;;
esac
# A bare run never touches container storage, so a TAG with a clean-only request is a mistake:
# refuse.
if [ "$CLEAN" -eq 1 ] && [ "$CONTAINER" -eq 0 ] && [ "$HAVE_TAG" -eq 1 ]; then
	echo "$PROG: --clean without --container takes no TAG (got: $TAG_ARG)" >&2
	usage >&2
	exit 2
fi

RULE="================================================================================"
THIN="--------------------------------------------------------------------------------"

# Gate 7's targets are read from release.yml, never copied. The parser refuses the job unless it has
# exactly the three lines gate 7 models and only the matrix keys target / check_args / clippy, so
# the gate cannot go silently stale.
# awk/grep/sed only (no yq or python in the image); no regex intervals in awk (mawk).
XT_SCRIPT_DIR=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)
XT_WORKFLOW="$XT_SCRIPT_DIR/../.github/workflows/release.yml"
XT_CHECK_LINE='run: cargo check --locked --target "${{ matrix.target }}" ${{ matrix.check_args }}'
XT_IF_LINE='if: matrix.clippy'
XT_CLIPPY_LINE='run: cargo clippy --locked --target "${{ matrix.target }}" --all-targets -- -D warnings'

# One `target<TAB>check_args<TAB>clippy` line per include entry; on refusal the reason on stderr.
# Absent check_args is empty and absent clippy false, as in CI.
xt_parse_matrix() {
	local yml="$1"
	if [ ! -f "$yml" ]; then
		echo "cannot read $yml" >&2
		return 1
	fi
	awk -v CHECK="$XT_CHECK_LINE" -v IFL="$XT_IF_LINE" -v CLIP="$XT_CLIPPY_LINE" '
function trim(s) { gsub(/^[ \t\r]+|[ \t\r]+$/, "", s); return s }
function unq(s) {
	s = trim(s)
	if (length(s) >= 2 && substr(s, 1, 1) == "\"" && substr(s, length(s), 1) == "\"") {
		s = substr(s, 2, length(s) - 2)
	}
	return s
}
function refuse(msg) { print "release.yml cross-target-check: " msg > "/dev/stderr"; failed = 1; exit 1 }
BEGIN { injob = 0; seen = 0; inmatrix = 0; inc = 0; n = 0; nchk = 0; nif = 0; nclip = 0; mchild = -1; failed = 0 }
{
	t = trim($0)
	if (t == "" || substr(t, 1, 1) == "#") next
	match($0, /^ */); ind = RLENGTH
	if (!injob) {
		if (!seen && $0 ~ /^  cross-target-check:[ \t\r]*$/) { injob = 1; seen = 1 }
		next
	}
	# The job ends at the next 2-space-indent (or shallower) non-comment key.
	if (ind <= 2) { injob = 0; inmatrix = 0; inc = 0; next }

	if (t == CHECK) nchk++
	else if (t == IFL) nif++
	else if (t == CLIP) nclip++

	if (t == "matrix:") { inmatrix = 1; mind = ind; mchild = -1; inc = 0; next }
	if (inmatrix && ind <= mind) { inmatrix = 0; inc = 0 }
	if (inmatrix) {
		if (mchild < 0) mchild = ind
		if (ind == mchild) {
			k = t; sub(/:.*$/, "", k)
			if (k != "include") refuse("matrix key \"" k "\" is not modelled by gate 7 (only include is)")
			inc = 1
			next
		}
		if (inc) {
			if (substr(t, 1, 2) == "- ") { body = trim(substr(t, 3)); fresh = 1 } else { body = t; fresh = 0 }
			c = index(body, ":")
			if (c == 0) refuse("unparseable include line: " t)
			k = trim(substr(body, 1, c - 1)); v = unq(substr(body, c + 1))
			if (fresh) {
				if (k != "target") refuse("include entry starts with key \"" k "\", expected \"- target:\"")
				n++; tgt[n] = v; chk[n] = ""; clp[n] = "false"
			} else {
				if (n == 0) refuse("key \"" k "\" appears before any \"- target:\" entry")
				if (k == "check_args") chk[n] = v
				else if (k == "clippy") clp[n] = v
				else refuse("matrix key \"" k "\" is not modelled by gate 7 (only target, check_args, clippy are)")
			}
		}
	}
}
END {
	if (failed) exit 1
	if (!seen) refuse("no cross-target-check job found")
	if (n == 0) refuse("zero matrix include entries found")
	if (nchk != 1) refuse("the job no longer has exactly one Check line gate 7 models: " CHECK)
	if (nif != 1) refuse("the job no longer has exactly one condition line gate 7 models: " IFL)
	if (nclip != 1) refuse("the job no longer has exactly one Clippy line gate 7 models: " CLIP)
	for (i = 1; i <= n; i++) printf "%s\t%s\t%s\n", tgt[i], chk[i], clp[i]
}
' "$yml"
}

# Values reach cargo argv and a docker build arg, so each is validated against a strict shape.
xt_load() {
	XT_TARGETS=()
	XT_ARGS=()
	XT_CLIPPY=()
	local out line tgt rest chk clp tok toks
	local tgt_re='^[a-z0-9_]+(-[a-z0-9_.]+){2,3}$'
	local flag_re='^--?[A-Za-z0-9][A-Za-z0-9_-]*$'
	if ! out=$(xt_parse_matrix "$XT_WORKFLOW"); then
		return 1
	fi
	while IFS= read -r line; do
		[ -n "$line" ] || continue
		# Not `read`: under IFS=tab an empty check_args would collapse and shift the fields.
		tgt=${line%%$'\t'*}
		rest=${line#*$'\t'}
		chk=${rest%%$'\t'*}
		clp=${rest#*$'\t'}
		if ! [[ $tgt =~ $tgt_re ]]; then
			echo "release.yml cross-target-check: invalid target \"$tgt\"" >&2
			return 1
		fi
		toks=()
		read -ra toks <<<"$chk"
		for tok in "${toks[@]}"; do
			if ! [[ $tok =~ $flag_re ]]; then
				echo "release.yml cross-target-check: invalid check_args token \"$tok\" for $tgt" >&2
				return 1
			fi
		done
		if [ "$clp" != "true" ] && [ "$clp" != "false" ]; then
			echo "release.yml cross-target-check: clippy must be true or false for $tgt, got \"$clp\"" >&2
			return 1
		fi
		XT_TARGETS+=("$tgt")
		XT_ARGS+=("$chk")
		XT_CLIPPY+=("$clp")
	done <<<"$out"
	if [ "${#XT_TARGETS[@]}" -eq 0 ]; then
		echo "release.yml cross-target-check: zero matrix entries" >&2
		return 1
	fi
	return 0
}

# The toolchain of the msrv job's last dtolnay/rust-toolchain step: the `toolchain` input, else a
# ref naming a version or channel; nothing if neither or `with:` is not a block.
msrv_job_toolchain() {
	awk '
function trim(s) { gsub(/^[ \t\r]+|[ \t\r]+$/, "", s); return s }
function val(s, q) {
	sub(/[ \t]#.*$/, "", s); s = trim(s); q = substr(s, 1, 1)
	if (length(s) >= 2 && (q == "\"" || q == "\047") && substr(s, length(s), 1) == q) s = substr(s, 2, length(s) - 2)
	return s
}
function end_step() {
	if (ref != "") {
		if (input != "") found = input
		else if (flow || (length(ref) == 40 && ref !~ /[^0-9a-f]/)) found = ""
		else found = ref
	}
	ref = ""; input = ""; flow = 0; withind = -1
}
BEGIN { injob = 0; stepind = -1; withind = -1; found = ""; ref = ""; input = ""; flow = 0 }
{
	t = trim($0)
	if (t == "" || substr(t, 1, 1) == "#") next
	match($0, /^ */); ind = RLENGTH
	if (ind <= 2) { injob = ($0 ~ /^  msrv:[ \t\r]*$/); next }
	if (!injob) next
	if (substr(t, 1, 2) == "- " && (stepind < 0 || ind == stepind)) {
		end_step(); stepind = ind
		t = substr(t, 3); match(t, /^ */); ind += 2 + RLENGTH; t = trim(t)
	}
	c = index(t, ":")
	if (c == 0) next
	k = substr(t, 1, c - 1); v = val(substr(t, c + 1))
	if (withind >= 0 && ind <= withind) withind = -1
	if (withind >= 0) { if (k == "toolchain") input = v }
	else if (k == "uses" && index(v, "dtolnay/rust-toolchain@") == 1) ref = substr(v, 24)
	else if (k == "with") { withind = ind; flow = (v != "") }
}
END { end_step(); print found }
' "$1"
}

# Must exit before the EXIT trap is installed: its seven-gate summary would describe gates this
# process never ran.
if [ "$CONTAINER" -eq 1 ] || [ "$CLEAN" -eq 1 ]; then
	# Recursion guard; the dispatch never passes --container inward.
	if [ -n "${PRE_TAG_CHECK_IN_CONTAINER:-}" ]; then
		echo "$RULE" >&2
		if [ "$CONTAINER" -eq 1 ]; then
			RECURSION_ASKED="--container"
		else
			RECURSION_ASKED="--clean"
		fi
		echo "HARD ERROR: $RECURSION_ASKED requested while PRE_TAG_CHECK_IN_CONTAINER is set." >&2
		echo "That variable means this process is ALREADY the in-container run, so" >&2
		echo "honouring the flag would drive the container runtime from inside a" >&2
		echo "container (build an image, start the whole gate suite again, or delete" >&2
		echo "the cache volumes under a live run). Drop the flag: the inner run is a" >&2
		echo "bare run." >&2
		echo "$RULE" >&2
		exit 2
	fi

	# A usage error, so checked before any side effect. The value reaches a root script that deletes
	# files: 1-9 digits, passed as an argument, never spliced.
	if [ "$CONTAINER" -eq 1 ]; then
		CACHE_MAX_GB_RAW="${PRE_TAG_CONTAINER_CACHE_MAX_GB:-}"
		[ -n "$CACHE_MAX_GB_RAW" ] || CACHE_MAX_GB_RAW=20
		case "$CACHE_MAX_GB_RAW" in
		*[!0-9]*)
			CACHE_MAX_GB_BAD=1
			;;
		*)
			CACHE_MAX_GB_BAD=0
			[ "${#CACHE_MAX_GB_RAW}" -le 9 ] || CACHE_MAX_GB_BAD=1
			;;
		esac
		if [ "$CACHE_MAX_GB_BAD" -eq 1 ]; then
			echo "$PROG: PRE_TAG_CONTAINER_CACHE_MAX_GB must be a whole number of GB (1-9 decimal digits), got: '$CACHE_MAX_GB_RAW'" >&2
			usage >&2
			exit 2
		fi
		# 10# so 08 is not read as bad octal. GB is 10^9 bytes; 0 wipes on every run.
		CACHE_MAX_GB=$((10#$CACHE_MAX_GB_RAW))
		CACHE_CAP_BYTES=$((CACHE_MAX_GB * 1000000000))
	fi

	# The matrix must parse before any side effect: an image built around an unmodelable matrix would
	# certify nothing.
	if [ "$CONTAINER" -eq 1 ]; then
		if ! xt_load; then
			echo "$RULE" >&2
			echo "HARD ERROR: could not derive the cross-target matrix from release.yml (see above)." >&2
			echo "THIS RUN HAS CERTIFIED NOTHING. No gate ran." >&2
			echo "$THIN" >&2
			echo "Gate 7 refuses a matrix or job it cannot model: update gate 7 in" >&2
			echo "scripts/pre-tag-check.sh together with release.yml, then re-run." >&2
			echo "$RULE" >&2
			exit 1
		fi
		CONTAINER_CROSS_TARGETS="${XT_TARGETS[*]}"
	fi

	# `<runtime> info`, not `command -v`: a binary whose daemon does not answer is unusable.
	if [ -n "${PRE_TAG_CONTAINER_RUNTIME:-}" ]; then
		RUNTIME_CANDIDATES="$PRE_TAG_CONTAINER_RUNTIME"
	else
		RUNTIME_CANDIDATES="docker podman"
	fi
	RUNTIME=""
	for candidate in $RUNTIME_CANDIDATES; do
		if command -v "$candidate" >/dev/null 2>&1 && "$candidate" info >/dev/null 2>&1; then
			RUNTIME="$candidate"
			break
		fi
	done

	if [ -z "$RUNTIME" ]; then
		echo "$RULE" >&2
		echo "HARD ERROR: no usable container runtime." >&2
		echo "$THIN" >&2
		echo "Tried: $RUNTIME_CANDIDATES" >&2
		echo "(a runtime counts as usable only when its binary is on PATH AND" >&2
		echo " \`<runtime> info\` succeeds — an unreachable daemon is not a runtime)." >&2
		echo "$THIN" >&2
		if [ "$CONTAINER" -eq 0 ]; then
			echo "--clean REMOVED NOTHING: there is no runtime to remove anything with." >&2
			echo "Start a container runtime, or set PRE_TAG_CONTAINER_RUNTIME to one that" >&2
			echo "works, and re-run." >&2
		else
			echo "THIS RUN HAS CERTIFIED NOTHING. No gate ran." >&2
			echo >&2
			echo "There is deliberately NO FALLBACK to a local run. A silent fallback" >&2
			echo "would recreate the exact blind spot --container exists to close: a" >&2
			echo "green local gate on the one thing CI is red on. This machine has GSD" >&2
			echo "installed, so the router-conformance oracle test, which has actually" >&2
			echo "blocked publication, passes here on the trees CI rejects." >&2
			echo >&2
			echo "Start a container runtime, or set PRE_TAG_CONTAINER_RUNTIME to one that" >&2
			echo "works, and re-run. To knowingly run the weaker local gates instead, drop" >&2
			echo "--container; a green bare run does not certify the publish job." >&2
		fi
		echo "$RULE" >&2
		exit 1
	fi

	# From the script's own location: this runs before the repo-root check.
	CONTAINER_SCRIPT_DIR=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)
	CONTAINER_REPO_ROOT=$(cd -- "$CONTAINER_SCRIPT_DIR/.." && pwd)
	CONTAINER_IMAGE_REPO="gsdmm-pre-tag-check"
	CONTAINER_IMAGE="$CONTAINER_IMAGE_REPO:latest"
	CONTAINER_TARGET_VOL="gsdmm-pretag-target"
	CONTAINER_CARGO_VOL="gsdmm-pretag-cargo-home"
	CONTAINER_RUN_NAME="gsdmm-pretag-run"
	# Deletions go by exact name or this label, never global; the volume names are needed too, as a
	# volume cannot be relabeled. gsdmm-target and gsdmm-cargo are not ours.
	CONTAINER_LABEL="gsdmm.pre-tag-check=1"

	# A container of this name may be a live run on the same volumes: report it, never remove it.
	if "$RUNTIME" container inspect "$CONTAINER_RUN_NAME" >/dev/null 2>&1; then
		echo "$RULE" >&2
		echo "HARD ERROR: a container named $CONTAINER_RUN_NAME already exists." >&2
		echo "Another --container run is going on, or one was cut off. Both would work on" >&2
		echo "the same cache volumes, so nothing was started or removed." >&2
		echo "If no run is going on, remove it and start again:" >&2
		echo "    $RUNTIME rm -f $CONTAINER_RUN_NAME" >&2
		echo "$RULE" >&2
		exit 1
	fi

	# Removes only our two volumes and our images (repository or label), never a global prune;
	# something present that cannot be removed is a hard error.
	if [ "$CLEAN" -eq 1 ]; then
		echo "$RULE"
		echo "!!! CLEAN !!!"
		echo "$THIN"
		echo "  runtime : $RUNTIME"
		echo "$THIN"
		CLEAN_FAILED=""
		for vol in "$CONTAINER_TARGET_VOL" "$CONTAINER_CARGO_VOL"; do
			if ! "$RUNTIME" volume inspect "$vol" >/dev/null 2>&1; then
				echo "  volume $vol: already absent"
			elif "$RUNTIME" volume rm "$vol" >/dev/null; then
				echo "  volume $vol: removed"
			else
				echo "  volume $vol: REMOVAL FAILED" >&2
				CLEAN_FAILED="$CLEAN_FAILED volume:$vol"
			fi
		done
		CLEAN_IMAGE_IDS=$(
			{
				"$RUNTIME" image ls -q "$CONTAINER_IMAGE_REPO"
				"$RUNTIME" image ls -q --filter "label=$CONTAINER_LABEL"
			} 2>/dev/null | sort -u
		)
		if [ -z "$CLEAN_IMAGE_IDS" ]; then
			echo "  images: no image present"
		else
			for img in $CLEAN_IMAGE_IDS; do
				# -f: one ID may carry several tags, which a plain rm refuses.
				if "$RUNTIME" image rm -f "$img" >/dev/null; then
					echo "  image $img: removed"
				else
					echo "  image $img: REMOVAL FAILED" >&2
					CLEAN_FAILED="$CLEAN_FAILED image:$img"
				fi
			done
		fi
		if [ -n "$CLEAN_FAILED" ]; then
			echo "$RULE" >&2
			echo "HARD ERROR: could not remove:$CLEAN_FAILED" >&2
			echo "Something may still be using it (a running container?). No run follows." >&2
			echo "$RULE" >&2
			exit 1
		fi
		if [ "$CONTAINER" -eq 0 ]; then
			echo "$THIN"
			echo "  clean complete; no gate was run (see --help)."
			echo "$RULE"
			exit 0
		fi
		echo "$THIN"
		echo "  clean complete; continuing to a COLD container run."
		echo "$RULE"
		echo
	fi

	echo "$RULE"
	echo "!!! CONTAINER MODE !!!"
	echo "$THIN"
	echo "  runtime    : $RUNTIME"
	echo "  image      : $CONTAINER_IMAGE"
	echo "  dockerfile : $CONTAINER_SCRIPT_DIR/pre-tag-check.Dockerfile"
	echo "  repo       : $CONTAINER_REPO_ROOT -> /work"
	echo "  cache cap  : $CACHE_MAX_GB GB per volume (PRE_TAG_CONTAINER_CACHE_MAX_GB)"
	echo "  cross tgts : $CONTAINER_CROSS_TARGETS (from release.yml cross-target-check)"
	echo "$THIN"
	echo "  The gates below run inside an ubuntu-24.04 lookalike, after the SAME"
	echo "  scripts/install-conformance-oracle.sh the publish job calls has"
	echo "  provisioned the conformance oracle in there. What you are about to read"
	echo "  is the inner run's own banner and summary."
	echo "$RULE"
	echo

	# Built every time, so the image is never stale; RUST_STABLE_STAMP (UTC date) refreshes `stable`
	# daily. The target list comes from release.yml, so the image cannot drift.
	RUST_STABLE_STAMP=$(date -u +%F)
	echo "+ $RUNTIME build --label $CONTAINER_LABEL --build-arg RUST_STABLE_STAMP=$RUST_STABLE_STAMP --build-arg PRE_TAG_CROSS_TARGETS=\"$CONTAINER_CROSS_TARGETS\" -t $CONTAINER_IMAGE -f pre-tag-check.Dockerfile $CONTAINER_SCRIPT_DIR"
	if ! "$RUNTIME" build \
		--label "$CONTAINER_LABEL" \
		--build-arg "RUST_STABLE_STAMP=$RUST_STABLE_STAMP" \
		--build-arg "PRE_TAG_CROSS_TARGETS=$CONTAINER_CROSS_TARGETS" \
		-t "$CONTAINER_IMAGE" \
		-f "$CONTAINER_SCRIPT_DIR/pre-tag-check.Dockerfile" \
		"$CONTAINER_SCRIPT_DIR"; then
		echo "$RULE" >&2
		echo "HARD ERROR: the image build failed. THIS RUN HAS CERTIFIED NOTHING." >&2
		echo "No fallback to a local run; see --help." >&2
		echo "$RULE" >&2
		exit 1
	fi
	echo

	# Only dangling images with our label. The BuildKit cache is left alone: its prune would hit other
	# projects.
	echo "+ $RUNTIME image prune -f --filter label=$CONTAINER_LABEL"
	if ! "$RUNTIME" image prune -f --filter "label=$CONTAINER_LABEL"; then
		echo "WARNING: pruning this script's dangling images failed; continuing." >&2
	fi
	echo

	# Named volumes keep the cargo cache, each wiped when over the cap. Inspect before create: podman
	# errors on an existing name, docker ignores its labels.
	for vol in "$CONTAINER_TARGET_VOL" "$CONTAINER_CARGO_VOL"; do
		if ! "$RUNTIME" volume inspect "$vol" >/dev/null 2>&1; then
			if ! "$RUNTIME" volume create --label "$CONTAINER_LABEL" "$vol" >/dev/null; then
				echo "$RULE" >&2
				echo "HARD ERROR: could not create the cache volume $vol." >&2
				echo "THIS RUN HAS CERTIFIED NOTHING; there is no fallback to a local run." >&2
				echo "$RULE" >&2
				exit 1
			fi
		fi
	done

	# Volumes are root-owned and the gate run is not, so a root step chowns them; it never mounts the
	# repo. The script is single-quoted: host values arrive only as arguments.
	CONTAINER_PREP_SCRIPT='
set -eu
mode=$1
cap=$2
owner=$3
shift 3
cap_h=$(numfmt --to=si "$cap")
for pair in "$@"; do
	name=${pair%%=*}
	mount=${pair#*=}
	bytes=$(du -sb "$mount" | cut -f1)
	human=$(numfmt --to=si "$bytes")
	if [ "$mode" = report ]; then
		echo "post-run cache size: $name  $human ($bytes bytes)"
		if [ "$bytes" -gt "$cap" ]; then
			echo "  over the cap of $cap_h: it will be wiped at the start of the next --container run"
		fi
		continue
	fi
	if [ "$bytes" -gt "$cap" ]; then
		echo "cache volume $name: $human ($bytes bytes), cap $cap_h -> WIPING"
		echo "  !!! contents exceed the cap, so this volume is wiped and the next build is COLD !!!"
		find "$mount" -mindepth 1 -delete
		after=$(du -sb "$mount" | cut -f1)
		echo "  after wipe: $(numfmt --to=si "$after") ($after bytes)"
	else
		echo "cache volume $name: $human ($bytes bytes), cap $cap_h -> KEPT"
	fi
done
if [ "$mode" = prep ]; then
	for pair in "$@"; do
		chown -R "$owner" "${pair#*=}"
	done
fi
'
	if ! "$RUNTIME" run --rm -u 0:0 \
		-v "$CONTAINER_TARGET_VOL:/cargo-target" \
		-v "$CONTAINER_CARGO_VOL:/cargo-home" \
		"$CONTAINER_IMAGE" \
		bash -c "$CONTAINER_PREP_SCRIPT" prep-script prep "$CACHE_CAP_BYTES" "$(id -u):$(id -g)" \
		"$CONTAINER_TARGET_VOL=/cargo-target" "$CONTAINER_CARGO_VOL=/cargo-home"; then
		echo "$RULE" >&2
		echo "HARD ERROR: the cache-volume prep step (size check, cap wipe, chown to $(id -u):$(id -g)) failed." >&2
		echo "The gate run is unprivileged and would fail to write its build cache." >&2
		echo "THIS RUN HAS CERTIFIED NOTHING; there is no fallback to a local run." >&2
		echo "$RULE" >&2
		exit 1
	fi

	# Mirrors the publish job including its provisioning step.
	CONTAINER_INNER="./scripts/install-conformance-oracle.sh && ./scripts/pre-tag-check.sh"
	if [ "$HAVE_TAG" -eq 1 ]; then
		CONTAINER_INNER="$CONTAINER_INNER $(printf '%q' "$TAG_ARG")"
	fi

	CONTAINER_LOG_DIR=""
	print_container_logs() {
		# rmdir removes only an empty folder.
		if [ -z "$CONTAINER_LOG_DIR" ] || rmdir -- "$CONTAINER_LOG_DIR" 2>/dev/null; then
			echo "  gate logs: none were written to the host"
		else
			echo "  gate logs: $CONTAINER_LOG_DIR"
		fi
	}

	# bash as PID 1 ignores the client's signals, a trap waits for a foreground client, and --init
	# signals only the shell: so the client runs in the background and the trap kills the container by
	# name.
	stop_gate_run() {
		# $1 = signal name, $2 = exit status. A second Ctrl-C or writing to a closed output must not end
		# the kill.
		trap '' INT TERM HUP PIPE
		# Not `jobs`: after an interrupted `wait` it can list an ended client. $! is unset if none
		# started.
		local client="${!:-}"
		local killed=0 deadline=$((SECONDS + 10))
		# Repeated, as the signal can precede the container; then wait for the client (--rm removes the
		# container).
		while :; do
			if [ "$killed" -eq 0 ] && "$RUNTIME" kill "$CONTAINER_RUN_NAME" >/dev/null 2>&1; then
				killed=1
			fi
			{ [ -n "$client" ] && kill -0 "$client" 2>/dev/null; } || break
			[ "$SECONDS" -lt "$deadline" ] || break
			sleep 0.2
		done
		# A client cut off between create and start leaves a container `kill` refuses; the name was free
		# at start, so it is ours.
		if "$RUNTIME" container inspect "$CONTAINER_RUN_NAME" >/dev/null 2>&1; then
			"$RUNTIME" rm -f "$CONTAINER_RUN_NAME" >/dev/null 2>&1
		fi
		echo
		echo "$RULE"
		echo "!!! STOPPED by SIG$1. THIS RUN HAS CERTIFIED NOTHING. !!!"
		if { [ "$killed" -eq 0 ] && [ -n "$client" ] && kill -0 "$client" 2>/dev/null; } ||
			"$RUNTIME" container inspect "$CONTAINER_RUN_NAME" >/dev/null 2>&1; then
			echo "  The container could NOT be stopped and may still be running. Remove it with:"
			echo "      $RUNTIME rm -f $CONTAINER_RUN_NAME"
		fi
		print_container_logs
		echo "$RULE"
		exit "$2"
	}
	# Trap before creating the log folder: without one, bash forgets a SIGINT that comes during a short
	# command.
	trap 'stop_gate_run INT 130' INT
	trap 'stop_gate_run TERM 143' TERM
	trap 'stop_gate_run HUP 129' HUP

	# Same path inside and outside, so the printed log path is right on the host.
	if ! CONTAINER_LOG_DIR=$(mktemp -d "${TMPDIR:-/tmp}/pre-tag-check.XXXXXXXX") ||
		! CONTAINER_LOG_DIR=$(cd -- "$CONTAINER_LOG_DIR" && pwd); then
		echo "$RULE" >&2
		echo "HARD ERROR: could not create a folder for the gate logs." >&2
		echo "THIS RUN HAS CERTIFIED NOTHING. No gate ran." >&2
		echo "$RULE" >&2
		exit 1
	fi

	# --cpuset-cpus 0-3 matches the runner's 4 cores (parallelism changes which flakes show). Own
	# CARGO_TARGET_DIR spares the host cache; CARGO_INCREMENTAL=0 mirrors CI and stops
	# debug/incremental regrowing.
	"$RUNTIME" run --rm --name "$CONTAINER_RUN_NAME" \
		-u "$(id -u):$(id -g)" \
		--cpuset-cpus 0-3 \
		-e HOME=/home/runner \
		-e CARGO_INCREMENTAL=0 \
		-e CARGO_TARGET_DIR=/cargo-target \
		-e CARGO_HOME=/cargo-home \
		-e PRE_TAG_CHECK_IN_CONTAINER=1 \
		-e PRE_TAG_LOG_DIR="$CONTAINER_LOG_DIR" \
		-v "$CONTAINER_LOG_DIR:$CONTAINER_LOG_DIR" \
		-v "$CONTAINER_REPO_ROOT:/work" \
		-w /work \
		-v "$CONTAINER_TARGET_VOL:/cargo-target" \
		-v "$CONTAINER_CARGO_VOL:/cargo-home" \
		"$CONTAINER_IMAGE" \
		bash -c "$CONTAINER_INNER" &
	wait "$!"
	CONTAINER_RC=$?
	trap - INT TERM HUP

	# Report only: read-only mounts, a failure never changes CONTAINER_RC.
	echo
	if ! "$RUNTIME" run --rm -u 0:0 \
		-v "$CONTAINER_TARGET_VOL:/cargo-target:ro" \
		-v "$CONTAINER_CARGO_VOL:/cargo-home:ro" \
		"$CONTAINER_IMAGE" \
		bash -c "$CONTAINER_PREP_SCRIPT" prep-script report "$CACHE_CAP_BYTES" - \
		"$CONTAINER_TARGET_VOL=/cargo-target" "$CONTAINER_CARGO_VOL=/cargo-home"; then
		echo "WARNING: could not measure the cache volumes after the run." >&2
	fi

	echo
	echo "$RULE"
	echo "!!! CONTAINER MODE — inner run exited $CONTAINER_RC !!!"
	echo "  The summary above is the inner run's. This process ran no gates of its"
	echo "  own and propagates that status verbatim."
	print_container_logs
	echo "$RULE"
	exit "$CONTAINER_RC"
fi

# Set everything the EXIT trap reads before installing it. "NOT REACHED", not skipped, for gates
# never run.
G1_STATUS="NOT REACHED"
G2_STATUS="NOT REACHED"
G3_STATUS="NOT REACHED"
G4_STATUS="NOT REACHED"
G5_STATUS="NOT REACHED"
G6_STATUS="NOT REACHED"
G7_STATUS="NOT REACHED"
G1_NOTE=""
G2_NOTE=""
G3_NOTE=""
G4_NOTE=""
G5_NOTE=""
G6_NOTE=""
G7_NOTE=""

LOG_DIR=""

gate_line() {
	# $1 = number, $2 = short name, $3 = status, $4 = note
	if [ -n "$4" ]; then
		printf '  gate %s  %-26s %-11s (%s)\n' "$1" "$2" "$3" "$4"
	else
		printf '  gate %s  %-26s %s\n' "$1" "$2" "$3"
	fi
}

print_summary() {
	echo
	echo "$RULE"
	echo "=== PRE-TAG SUMMARY ==="
	echo "$THIN"
	gate_line 1 "tag / Cargo.toml version" "$G1_STATUS" "$G1_NOTE"
	gate_line 2 "MSRV check" "$G2_STATUS" "$G2_NOTE"
	gate_line 3 "cargo build --locked" "$G3_STATUS" "$G3_NOTE"
	gate_line 4 "cargo test --locked" "$G4_STATUS" "$G4_NOTE"
	gate_line 5 "cargo clippy --all-targets" "$G5_STATUS" "$G5_NOTE"
	gate_line 6 "cargo package --locked" "$G6_STATUS" "$G6_NOTE"
	gate_line 7 "cross-target check+clippy" "$G7_STATUS" "$G7_NOTE"
	echo "$THIN"
	if [ -n "$LOG_DIR" ]; then
		echo "  gate logs: $LOG_DIR"
	else
		echo "  gate logs: none created (exited before any gate ran)"
	fi

	echo "$THIN"
	echo "  The exit code reflects GATE FAILURES ONLY. SKIPPED is not a failure."
	echo "$RULE"
}

trap 'rc=$?; print_summary; exit "$rc"' EXIT

if [ -n "${PRE_TAG_LOG_DIR:-}" ] && [ -d "$PRE_TAG_LOG_DIR" ] && [ -w "$PRE_TAG_LOG_DIR" ]; then
	LOG_DIR="$PRE_TAG_LOG_DIR"
else
	# A rootless runtime may map the uid to one that cannot write to the host folder.
	[ -z "${PRE_TAG_LOG_DIR:-}" ] ||
		echo "PRE_TAG_LOG_DIR ($PRE_TAG_LOG_DIR) is not writable; the gate logs stay in the container."
	LOG_DIR=$(mktemp -d "${TMPDIR:-/tmp}/pre-tag-check.XXXXXXXX")
fi
echo "Gate logs will be written under: $LOG_DIR"
# Lints differ between releases, so a verdict means little without the versions.
echo "Rust toolchain: $(rustc --version 2>&1), $(cargo clippy --version 2>&1)"
echo

run_gate() {
	# Returns the command's status (PIPESTATUS[0]), never tee's.
	local logfile="$LOG_DIR/$1"
	shift
	echo "+ $*"
	"$@" 2>&1 | tee "$logfile"
	return "${PIPESTATUS[0]}"
}

section() {
	echo
	echo "$THIN"
	echo ">>> $*"
	echo "$THIN"
}

# Mirrors the publish job's tag check, leading-v strip included.
section "GATE 1 — tag vs Cargo.toml version"
CARGO_META=$(cargo metadata --no-deps --format-version 1 2>/dev/null)
CRATE_VERSION=$(printf '%s' "$CARGO_META" | jq -r '.packages[0].version' 2>/dev/null)

if [ -z "$CRATE_VERSION" ] || [ "$CRATE_VERSION" = "null" ]; then
	G1_STATUS="FAILED"
	G1_NOTE="could not read a version from cargo metadata"
	echo "FAILED: cargo metadata did not yield .packages[0].version."
elif [ "$HAVE_TAG" -eq 0 ]; then
	G1_STATUS="SKIPPED"
	G1_NOTE="no tag argument"
	echo "Crate version (Cargo.toml): $CRATE_VERSION"
	echo "SKIPPED: no tag argument given, so there is nothing to compare it to."
	echo "         Re-run as: ./scripts/pre-tag-check.sh v$CRATE_VERSION"
else
	TAG_VERSION="${TAG_ARG#v}"
	echo "Tag argument      : $TAG_ARG  (version part: $TAG_VERSION)"
	echo "Crate version     : $CRATE_VERSION"
	if [ "$TAG_VERSION" = "$CRATE_VERSION" ]; then
		G1_STATUS="PASS"
		echo "PASS: the tag names the version this manifest carries."
	else
		G1_STATUS="FAILED"
		G1_NOTE="tag $TAG_ARG != crate $CRATE_VERSION"
		echo
		echo "FAILED: tag $TAG_ARG does not match Cargo.toml version $CRATE_VERSION."
		echo "HARD STOP. Everything after this gate is minutes of compilation that"
		echo "cannot mean anything while the tag names a version the manifest does not"
		echo "carry. Fix Cargo.toml (release step 1) or the tag, then re-run."
		exit 1
	fi
fi

# The floor comes from cargo metadata's rust_version, as in the `msrv` job. In the container a
# missing toolchain FAILS (stale image pin); the job's toolchain is compared with the floor in both
# modes.
section "GATE 2 — MSRV (declared floor compiles)"
MANIFEST_MSRV=$(printf '%s' "$CARGO_META" | jq -r '.packages[0].rust_version' 2>/dev/null)

if [ -z "$MANIFEST_MSRV" ] || [ "$MANIFEST_MSRV" = "null" ]; then
	# CI errors here too: not a skip.
	G2_STATUS="FAILED"
	G2_NOTE="Cargo.toml declares no rust-version"
	echo "FAILED: Cargo.toml declares no [package] rust-version; there is no floor"
	echo "        to certify. The msrv job in release.yml errors out on this too."
elif ! command -v rustup >/dev/null 2>&1 && [ -z "${PRE_TAG_CHECK_IN_CONTAINER:-}" ]; then
	G2_STATUS="SKIPPED"
	G2_NOTE="rustup not on PATH"
	echo "Declared floor: $MANIFEST_MSRV"
	echo "SKIPPED: rustup is not on PATH, so the floor toolchain cannot be selected."
else
	echo "Declared floor (Cargo.toml rust-version): $MANIFEST_MSRV"
	# Match the floor followed by '.', '-' or end ("1.88" vs "1.88.0-<triple>"). Never probe with
	# `cargo +<floor>`: rustup would download and install it.
	FLOOR_ESCAPED=$(printf '%s' "$MANIFEST_MSRV" | sed -E 's/\./\\./g')
	MSRV_TOOLCHAIN=$(rustup toolchain list 2>/dev/null | awk '{print $1}' | grep -E "^${FLOOR_ESCAPED}([.-]|$)" | head -1)
	if [ -z "$MSRV_TOOLCHAIN" ] && [ -n "${PRE_TAG_CHECK_IN_CONTAINER:-}" ]; then
		G2_STATUS="FAILED"
		G2_NOTE="the image has no toolchain for floor $MANIFEST_MSRV"
		echo "FAILED: this image has no toolchain for the declared floor $MANIFEST_MSRV. When the"
		echo "        floor moves, change the pin in scripts/pre-tag-check.Dockerfile and the"
		echo "        \`toolchain\` input of the msrv job in release.yml with it."
	elif [ -z "$MSRV_TOOLCHAIN" ]; then
		G2_STATUS="SKIPPED"
		G2_NOTE="no installed toolchain for floor $MANIFEST_MSRV"
		echo
		echo "  >>> SKIPPED — THIS GATE DID NOT PASS. <<<"
		echo "  No installed rustup toolchain matches the declared floor $MANIFEST_MSRV."
		echo "  Nothing was installed (deliberately). To actually run this gate:"
		echo "      rustup toolchain install $MANIFEST_MSRV"
		echo "  Until then CI's msrv job is the only thing checking the floor."
	else
		echo "Using installed toolchain: $MSRV_TOOLCHAIN"
		if run_gate "gate2-msrv.log" cargo +"$MSRV_TOOLCHAIN" check --all-targets --locked; then
			G2_STATUS="PASS"
		else
			G2_STATUS="FAILED"
			G2_NOTE="cargo +$MSRV_TOOLCHAIN check failed"
		fi
	fi
fi

if [ -n "$MANIFEST_MSRV" ] && [ "$MANIFEST_MSRV" != "null" ]; then
	MSRV_JOB_TOOLCHAIN=$(msrv_job_toolchain "$XT_WORKFLOW")
	# Major and minor, as the msrv job itself compares them.
	if [ "$(printf '%s' "$MSRV_JOB_TOOLCHAIN" | cut -d. -f1,2)" = "$(printf '%s' "$MANIFEST_MSRV" | cut -d. -f1,2)" ]; then
		echo "release.yml's msrv job installs $MSRV_JOB_TOOLCHAIN, which is the declared floor."
	else
		G2_STATUS="FAILED"
		G2_NOTE="${G2_NOTE:+$G2_NOTE; }msrv job installs ${MSRV_JOB_TOOLCHAIN:-none}, the floor is $MANIFEST_MSRV"
		echo "FAILED: the declared floor is $MANIFEST_MSRV, but the toolchain that the msrv job in"
		echo "        release.yml installs is: ${MSRV_JOB_TOOLCHAIN:-none that this gate can read}."
		echo "        That job would fail after the tag is pushed. Correct its \`toolchain\` input."
	fi
fi

section "GATE 3 — cargo build --release --locked"
if run_gate "gate3-build.log" cargo build --release --locked; then
	G3_STATUS="PASS"
else
	G3_STATUS="FAILED"
	G3_NOTE="see gate3-build.log"
fi

# `--no-fail-fast` as in CI, or the first failing test binary hides every later suite.
section "GATE 4 — cargo test --locked --no-fail-fast"
if run_gate "gate4-test.log" cargo test --locked --no-fail-fast; then
	G4_STATUS="PASS"
else
	G4_STATUS="FAILED"
	G4_NOTE="see gate4-test.log"
fi

# `--all-targets`: Linux-only tests compile in neither of gate 7's foreign targets, so only this
# gate lints them.
section "GATE 5 — cargo clippy --locked --all-targets -- -D warnings"
if run_gate "gate5-clippy.log" cargo clippy --locked --all-targets -- -D warnings; then
	G5_STATUS="PASS"
else
	G5_STATUS="FAILED"
	G5_NOTE="see gate5-clippy.log"
fi

# Mirrors `cargo publish --locked` without the upload, and reads no token; the tarball build catches
# bad excludes.
# --allow-dirty: the release steps leave the version bump uncommitted. No --offline or fallback:
# `cargo package` contacts the index even with a warm cache; for an offline bare run use
# CARGO_NET_OFFLINE=true.
section "GATE 6 — cargo package --locked (the publish step's tarball verify; never uploads)"
if run_gate "gate6-package.log" cargo package --locked --allow-dirty; then
	G6_STATUS="PASS"
else
	G6_STATUS="FAILED"
	G6_NOTE="see gate6-package.log"
fi

# Advisory only, never changes the verdict; the pathspec is the packaged paths that affect
# compilation.
if DIRTY_PATHS=$(git status --porcelain --untracked-files=all -- src tests Cargo.toml Cargo.lock 2>/dev/null); then
	if [ -n "$DIRTY_PATHS" ]; then
		DIRTY_COUNT=$(printf '%s\n' "$DIRTY_PATHS" | wc -l | tr -d ' ')
		echo
		echo "ADVISORY: --allow-dirty packaged these uncommitted paths. The publish job"
		echo "          packages only what is COMMITTED at the tag. An untracked (??) file"
		echo "          the crate needs passes this gate and FAILS the publish job."
		printf '%s\n' "$DIRTY_PATHS" | sed 's/^/  /'
		if [ "$G6_STATUS" = "PASS" ]; then
			G6_NOTE="packaged $DIRTY_COUNT uncommitted path(s); see gate output"
		fi
	fi
else
	echo
	echo "ADVISORY: dirty state unknown — git status failed (no repository, or a linked"
	echo "          worktree seen from inside the container). Verdict unchanged."
fi

# Runs release.yml's cross-target check + clippy per matrix target, as gates 3-5 lint only the host.
# Never installs targets: a missing one is SKIPPED bare, FAILED in the container (image drift).
# Clippy is skipped after a failed check, as in CI.
section "GATE 7 — cross-target check + clippy (release.yml cross-target-check matrix)"
if ! xt_load; then
	G7_STATUS="FAILED"
	G7_NOTE="could not derive the matrix from release.yml"
	echo "FAILED: release.yml's cross-target-check job could not be modelled (see the"
	echo "        reason above), so this gate cannot say what CI runs and certifies nothing."
elif ! command -v rustup >/dev/null 2>&1; then
	G7_STATUS="SKIPPED"
	G7_NOTE="rustup not on PATH"
	echo "SKIPPED: rustup is not on PATH, so installed targets cannot be listed."
else
	XT_INSTALLED=$(rustup target list --installed 2>/dev/null)
	G7_FAILED=""
	G7_SKIPPED=""
	for i in "${!XT_TARGETS[@]}"; do
		xt="${XT_TARGETS[$i]}"
		echo
		echo ">>> target $xt (check_args: ${XT_ARGS[$i]:-<none>}; clippy: ${XT_CLIPPY[$i]})"
		if ! printf '%s\n' "$XT_INSTALLED" | grep -Fxq -- "$xt"; then
			if [ -n "${PRE_TAG_CHECK_IN_CONTAINER:-}" ]; then
				G7_FAILED="$G7_FAILED $xt(not installed: image drifted from release.yml)"
				echo "FAILED: $xt is not installed in this image. The image is built with"
				echo "        exactly release.yml's target list, so it has drifted; rebuild it."
			else
				G7_SKIPPED="$G7_SKIPPED $xt"
				echo "  >>> SKIPPED — THIS TARGET DID NOT PASS. <<<"
				echo "  $xt is not installed. Nothing was installed (deliberately). To run it:"
				echo "      rustup target add $xt"
			fi
			continue
		fi
		xt_args=()
		read -ra xt_args <<<"${XT_ARGS[$i]}"
		if ! run_gate "gate7-$xt-check.log" cargo check --locked --target "$xt" ${xt_args[@]+"${xt_args[@]}"}; then
			G7_FAILED="$G7_FAILED $xt(check)"
			echo "  (clippy not run for $xt: CI skips its Clippy step after a failed Check)"
		elif [ "${XT_CLIPPY[$i]}" = "true" ]; then
			if ! run_gate "gate7-$xt-clippy.log" cargo clippy --locked --target "$xt" --all-targets -- -D warnings; then
				G7_FAILED="$G7_FAILED $xt(clippy)"
			fi
		fi
	done
	if [ -n "$G7_FAILED" ]; then
		G7_STATUS="FAILED"
		G7_NOTE="failed:${G7_FAILED}"
	elif [ -n "$G7_SKIPPED" ]; then
		G7_STATUS="SKIPPED"
		G7_NOTE="not installed, rustup target add:${G7_SKIPPED}"
	else
		G7_STATUS="PASS"
		G7_NOTE="${#XT_TARGETS[@]} targets"
	fi
fi

OVERALL_RC=0
for st in "$G1_STATUS" "$G2_STATUS" "$G3_STATUS" "$G4_STATUS" "$G5_STATUS" "$G6_STATUS" "$G7_STATUS"; do
	if [ "$st" = "FAILED" ]; then
		OVERALL_RC=1
	fi
done
exit "$OVERALL_RC"
