#!/bin/bash
# Prints the licences of all crates that end up in the binary. Needs jq and fetched crates.
# Licence files that are left out are named on stderr.
set -euo pipefail
export LC_ALL=C.UTF-8
cd "$(dirname "$0")/.."
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
stop() { echo "licenses.sh: $*" >&2; exit 1; }

linked=$(cargo tree --frozen --prefix none -e normal,no-proc-macro -f '{p}' |
    awk '{ print $1, substr($2, 2) }' | sort -u)
host=$(rustc -vV | sed -n 's/host: //p')
crates=$(cargo metadata --frozen --format-version 1 --filter-platform "$host" |
    jq -r --arg linked "$linked" '
    ($linked | split("\n") | map({(.): true}) | add) as $l
    | .packages[] | select(.source and $l["\(.name) \(.version)"])
    | [.name, .version, .license // "see below", (.authors | join(", ")), .manifest_path]
    | join("|")' | sort)

echo "nvoc-gui contains the crates below and the Rust standard library (MIT OR Apache-2.0)."
echo "The source of each crate is at https://crates.io/crates/NAME/VERSION."
echo
declare -A dirs
while IFS="|" read -r name version license authors manifest; do
    echo "$name $version: $license"
    dir=${manifest%/*}
    dirs[$dir]="$name $version"
    find "$dir" -type f \( -iname '*licen[cs]e*' -o -iname 'copying*' -o -iname 'copyright*' \
        -o -iname 'notice*' -o -ipath "$dir/*licen[cs]es/*" \) -printf '%P\n' >"$tmp/found"
    sort -o "$tmp/found" "$tmp/found"
    own=
    while read -r f; do
        case /${f,,} in
        */test/* | */tests/* | */*-tests/* | */example/* | */examples/*)
            echo "left out, for tests or examples: $name $version $f" >&2
            continue ;;
        *.svg)
            echo "left out, an image: $name $version $f" >&2
            continue ;;
        esac
        if [[ $f == */* ]]; then at=" ($f)"; else at='' own=yes; fi
        # The same text is printed once for all crates that have it.
        id=$(tr -s '[:space:]' ' ' <"$dir/$f" | sha256sum | cut -c1-64)
        [[ -e $tmp/$id.text ]] || cp "$dir/$f" "$tmp/$id.text"
        echo "$name $version$at" >>"$tmp/$id.crates"
    done <"$tmp/found"
    if [[ ! $own ]]; then
        [[ $license == *MIT* || $license == Apache-2.0 ]] || stop "$name: no licence"
        echo "$name $version, $license, by ${authors:-its contributors}" >>"$tmp/bare"
    fi
    [[ $name != gpui ]] || cp "$dir/LICENSE-APACHE" "$tmp/apache"
done <<<"$crates"

# Two notices that no file name gives away. Each check stops if the crates have changed.

# grep fails if nothing matches, and then the case is gone.
grep -rlF LICENSE.chromium "${!dirs[@]}" >"$tmp/chromium" ||
    stop "no crate refers to LICENSE.chromium any more"
while read -r f; do
    for dir in "${!dirs[@]}"; do
        [[ $f == "$dir"/* ]] || continue
        [[ ! -e $dir/LICENSE.chromium ]] || stop "${dirs[$dir]} has its own LICENSE.chromium now"
        by=$(grep -m1 -oE 'Copyright [0-9]+ The Chromium Authors.*' "$f") ||
            stop "$f does not name the Chromium authors any more"
        echo "${dirs[$dir]} (${f#"$dir"/}): $by" >>"$tmp/chromium.files"
    done
done <"$tmp/chromium"
sort -o "$tmp/chromium.files" "$tmp/chromium.files"
users=$(cut -d' ' -f1 "$tmp/chromium.files" | uniq | paste -sd' ')
[[ $users == "accesskit accesskit_atspi_common accesskit_consumer" ]] ||
    stop "other crates refer to LICENSE.chromium now: $users"

plasma=
for dir in "${!dirs[@]}"; do
    [[ ${dirs[$dir]} != "wayland-protocols-plasma "* ]] || plasma=$dir
done
[[ $plasma ]] || stop "wayland-protocols-plasma is not used any more"
others=()
for dir in "${!dirs[@]}"; do [[ $dir == "$plasma" ]] || others+=("$dir"); done
used=$(grep -rhoE --include='*.rs' 'wayland_protocols_plasma\b(::\w+)?' "${others[@]}" | sort -u) ||
    stop "no crate uses the code of wayland-protocols-plasma any more"
[[ $used == wayland_protocols_plasma::blur ]] ||
    stop "other parts of wayland-protocols-plasma are used now: $used"
xml=plasma-wayland-protocols/src/protocols/blur.xml
grep -qF "\"./$xml\"" "$plasma/src/lib.rs" || stop "wayland-protocols-plasma does not use $xml"
spdx=$(sed -n 's/^ *SPDX-License-Identifier: *//p' "$plasma/$xml")
[[ $spdx == LGPL-2.1-or-later ]] || stop "$xml has another licence now: ${spdx:-none}"
[[ -e $plasma/plasma-wayland-protocols/COPYING.LIB ]] || stop "the LGPL text is not in the crate"
holders=$(sed -n 's/^ *SPDX-FileCopyrightText: */    Copyright /p' "$plasma/$xml")
[[ $holders ]] || stop "$xml names no copyright holders"

rule() { printf '\n%80s\n' '' | tr ' ' -; }
for text in "$tmp"/*.text; do
    rule
    sort -u "${text%.text}.crates" | paste -sd, | sed 's/,/, /g' | fold -sw 80
    echo
    cat "$text"
done
rule
echo "Parts of these crates are derived from Chromium. Their sources refer to a file"
echo "LICENSE.chromium, which the crates do not contain. Below is that file from"
echo "https://github.com/AccessKit/accesskit."
echo
cat "$tmp/chromium.files"
echo
cat packaging/LICENSE.chromium
rule
echo "${dirs[$plasma]} generates Rust code from protocol descriptions. GPUI"
echo "uses the code from this one, which has a licence of its own:"
echo
echo "    File: $xml"
echo "    Licence: $spdx (the text is above)"
echo "$holders"
echo "    Source: https://crates.io/api/v1/crates/${dirs[$plasma]/ //}/download"
echo "    Upstream: https://github.com/KDE/plasma-wayland-protocols"
rule
echo "These crates come without a licence text of their own. The MIT License or the Apache"
echo "License 2.0 applies, as listed:"
echo
cat "$tmp/bare"
echo
tail -n +5 LICENSE
rule
cat "$tmp/apache"
