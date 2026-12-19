#!/bin/sh
# SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
# SPDX-License-Identifier: FSL-1.1-ALv2
#
# The toolchain of the FreeBSD VM in ci.yml (job `test-freebsd`): rust, bash, python3 and git
# from FreeBSD's packages. It is the VM action's `prepare`: it runs inside the VM, as root, and
# only when the prepared VM image was not in the cache. A change to this file changes the cache
# key, so the next run builds the image again.
#
# The fetch (the catalogue and every package) has a limit of its own, and one retry on another
# mirror. On 2026-12-04 the fetch of the rust package sat for 34 minutes and the job's limit
# ended the job before any of cig was built (#311). Every line this script prints starts with
# `freebsd-toolchain:` and says which mirror, how long, and whether the retry ran.
#
# The retry stays on HTTPS. FreeBSD's mirrors answer for the name of the repository
# (their certificate names pkg.freebsd.org and not themselves), so the retry points that name
# at one mirror's address in /etc/hosts until this script ends.
set -eu

PACKAGES="rust bash python3 git"
# Seconds for one fetch, the catalogue and the packages together. A quick mirror takes about 100
# (the catalogue is most of it); on 2026-12-04 the catalogue alone took 6.5 minutes.
FETCH_LIMIT=420
# Seconds for the install, which reads the fetched files. It takes about 40.
INSTALL_LIMIT=300
# The repository's name, the name its DNS SRV record hands out today, and the mirrors of the
# retry in the order they are tried (from the project's own `_http._tcp` SRV list).
REPO_HOST=pkg.freebsd.org
REPO_ALIAS=pkgmir.geo.freebsd.org
RETRY_MIRRORS="pkg0.nyi.freebsd.org pkg0.tuk.freebsd.org pkg0.pao.freebsd.org"
HOSTS=/etc/hosts
PIN_MARK="# freebsd-toolchain retry"

say() { printf 'freebsd-toolchain: %s\n' "$*"; }

ipv4_of() {
    { host -t A "$1" 2>/dev/null || true; } | awk '/ has address / { print $NF; exit }'
}

# The hosts a DNS SRV record names, on one line.
srv_targets() {
    { host -t SRV "$1" 2>/dev/null || true; } \
        | awk '/ SRV / { sub(/\.$/, "", $NF); printf "%s ", $NF }'
}

unpin() {
    if grep -q "$PIN_MARK" "$HOSTS" 2>/dev/null; then
        sed "/$PIN_MARK/d" "$HOSTS" > "$HOSTS.freebsd-toolchain"
        cat "$HOSTS.freebsd-toolchain" > "$HOSTS"
        rm -f "$HOSTS.freebsd-toolchain"
    fi
}
trap unpin EXIT

# One fetch under the limit. $1 = 1 or 2, $2 = the mirror as the log names it,
# $3 = the arguments of `pkg update`.
fetch_once() {
    say "fetch $1 of 2: from $2, limit $FETCH_LIMIT s"
    began=$(date +%s)
    status=0
    timeout -k 10 "$FETCH_LIMIT" \
        sh -c "$PKG update $3 && $PKG fetch -y -d pkg $PACKAGES" || status=$?
    took=$(($(date +%s) - began))
    case "$status" in
        0) say "fetch $1 of 2: done in $took s, from $2" ;;
        124 | 137) say "fetch $1 of 2: stopped at its limit after $took s, from $2" ;;
        *) say "fetch $1 of 2: pkg ended with status $status after $took s, from $2" ;;
    esac
    return "$status"
}

# The limit is timeout(1). Without it the fetch would have no limit, so say so and stop.
status=0
timeout 1 sleep 5 || status=$?
if [ "$status" -ne 124 ]; then
    say "timeout(1) did not stop a 5 s sleep after 1 s (status $status): the fetch would have no limit"
    exit 1
fi
say "the limit works here: timeout(1) stopped a 5 s sleep after 1 s"

# pkg can name the host of every file it fetches. Ask for that and nothing more, where this pkg
# takes the setting.
PKG=pkg
if [ "$(env PKG_DEBUG_FLAGS=fetch pkg config PKG_DEBUG_FLAGS 2>/dev/null || true)" = fetch ]; then
    PKG="env PKG_DEBUG_FLAGS=fetch pkg -d"
    say "pkg names the host of each file below (lines with 'fetching from')"
else
    say "this pkg does not name the host of each file; the mirror below is where DNS points"
fi

say "repositories: $(pkg -vv 2>/dev/null | awk '$1 == "url" { gsub(/[",]/, "", $3); printf "%s ", $3 }')"
target=$(srv_targets "_https._tcp.$REPO_HOST" | awk '{ print $1 }')
[ -n "$target" ] || target=$REPO_HOST
address=$(ipv4_of "$target")
first="$REPO_HOST as DNS gives it ($target${address:+ at $address})"

total_began=$(date +%s)
if fetch_once 1 "$first" ""; then
    used=$first
else
    second=""
    address=""
    for candidate in $RETRY_MIRRORS; do
        address=$(ipv4_of "$candidate")
        if [ -n "$address" ]; then
            second=$candidate
            break
        fi
    done
    if [ -z "$second" ]; then
        say "the retry has no mirror: none of $RETRY_MIRRORS has an address here"
        echo "::error title=FreeBSD toolchain::the fetch failed and no second mirror was found; cig was not built"
        exit 1
    fi
    names="$REPO_HOST $REPO_ALIAS $(srv_targets "_https._tcp.$REPO_HOST")$(srv_targets "_http._tcp.$REPO_HOST")"
    printf '%s %s %s\n' "$address" "$names" "$PIN_MARK" >> "$HOSTS"
    used="$second ($address, as $REPO_HOST in $HOSTS)"
    say "the retry: the first fetch failed or ran past its limit, the second goes to $second"
    say "the retry: $HOSTS now has: $(grep "$PIN_MARK" "$HOSTS")"
    echo "::warning title=FreeBSD toolchain::the first package fetch failed or ran past its $FETCH_LIMIT s; one retry on $second"
    if ! fetch_once 2 "$used" "-f"; then
        say "both fetches failed: no toolchain, cig is not built in this run"
        echo "::error title=FreeBSD toolchain::both package fetches failed (the second on $second); cig was not built"
        exit 1
    fi
fi
fetched=$(($(date +%s) - total_began))

# The same command as before this script, now from the fetched files: all it asks a mirror is
# whether the catalogue is still current.
began=$(date +%s)
status=0
# shellcheck disable=SC2086 # the list is split into words on purpose
timeout -k 10 "$INSTALL_LIMIT" pkg install -y $PACKAGES || status=$?
if [ "$status" -ne 0 ]; then
    say "install: pkg ended with status $status after $(($(date +%s) - began)) s (124 is the limit of $INSTALL_LIMIT s)"
    exit 1
fi
say "install: done in $(($(date +%s) - began)) s"

for tool in cargo rustc bash python3 git; do
    if ! command -v "$tool" > /dev/null 2>&1; then
        say "$tool is not on PATH after the install"
        exit 1
    fi
done
pkg clean -a -y > /dev/null 2>&1 || true
# The image is saved after this script: no pin of the retry may go with it.
unpin
if grep -q "$PIN_MARK" "$HOSTS"; then
    say "the retry's line is still in $HOSTS after unpinning"
    exit 1
fi
installed="$(pkg query '%n-%v' rust), $(rustc -V), $(cargo -V)"
say "toolchain: $installed"
echo "::notice title=FreeBSD toolchain::fetched in $fetched s from $used: $installed"
