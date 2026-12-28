#!/usr/bin/env bash
# w14: .rpm for Fedora/openSUSE/RHEL-family, the sibling of w13d_make_deb.sh.
# The W11 staging tree is ALREADY FHS (usr/bin/slooper + desktop entry +
# icon), so the .rpm packages that exact tree — same payload as the
# tar.zst and the .deb, never a parallel build (W13b rule: package the
# artifact, not the build).
#
#   usage: w14_make_rpm.sh <staged-pkg-dir> <version>
#     staged-pkg-dir = the "slooper-<ver>-linux-x86_64" directory the
#                      release.yml Stage+pack step produced
#     version        = that same <ver> (e.g. 0.22.0 or 0.22.0-dev.abc1234)
#
# Writes ./slooper-<nvr>.x86_64.rpm and prints the path. Needs rpmbuild
# (dnf install rpm-build); run on Fedora-family or in a fedora container.
#
# Dependency contract mirrors the deb's exactly (W13b measurement):
# hard deps are the load-time NEEDED set — left to rpm's OWN automatic
# requires so they track the real binary (libX11, libstdc++); jack,
# Wayland and GL are dlopen'd, so they enter only as weak Recommends —
# installing this package must never drag a sound server in.
set -euo pipefail

PKG="${1:?usage: w14_make_rpm.sh <staged-pkg-dir> <version>}"
VER="${2:?usage: w14_make_rpm.sh <staged-pkg-dir> <version>}"
[ -d "$PKG" ]        || { echo "FATAL: $PKG is not a directory" >&2; exit 2; }
[ -x "$PKG/usr/bin/slooper" ] || { echo "FATAL: $PKG/usr/bin/slooper missing/not executable — wrong staging dir?" >&2; exit 2; }
command -v rpmbuild >/dev/null || { echo "FATAL: rpmbuild not found (rpm-build package required)" >&2; exit 2; }

# rpm version rule: Version may not contain '-'. The dev form
# "<ver>-dev.<sha>" splits into Version=<ver> Release=0.dev.<sha> —
# the leading 0 makes it sort BELOW the final release, as it must.
if [[ "$VER" == *-dev.* ]]; then
  RPMVER="${VER%-dev.*}"
  RPMREL="0.dev.${VER##*-dev.}"
else
  RPMVER="$VER"
  RPMREL="1"
fi
case "$RPMVER" in
  *[!0-9a-zA-Z.+~]*) echo "FATAL: '$RPMVER' is not a valid rpm Version" >&2; exit 2 ;;
esac

ROOT="$(mktemp -d)"
trap 'rm -rf "$ROOT"' EXIT
SRC="$ROOT/SOURCES"
mkdir -p "$ROOT"/{BUILD,RPMS,SOURCES,SPECS,SRPMS} "$SRC/usr/bin" "$SRC/usr/share/applications" "$SRC/usr/share/pixmaps"
cp -a "$PKG/usr/bin/slooper"               "$SRC/usr/bin/"
cp -a "$PKG/usr/share/applications/slooper.desktop" "$SRC/usr/share/applications/"
cp -a "$PKG/usr/share/pixmaps/slooper.png" "$SRC/usr/share/pixmaps/"
ICON_SIZES="16 24 32 48 64 128 256"
for s in $ICON_SIZES; do
  install -Dm644 "$PKG/usr/share/icons/hicolor/${s}x$s/apps/slooper.png" \
    "$SRC/usr/share/icons/hicolor/${s}x$s/apps/slooper.png"
done
tar -C "$SRC" -czf "$SRC/slooper-$RPMVER-usr.tar.gz" usr
# License docs ride as separate sources (t_2d1da517): the embedded piano
# blob derives from the GPL-2 TimGM6mb soundfont, so the rpm must ship
# notice + full GPL-2 text in its docdir. v336 (t_76bb6854): the bundled
# 24-EDO pack subsets Bravura (SIL OFL 1.1) — its full text rides too.
cp -a "$PKG/LICENSE" "$PKG/LICENSE-GPL-2.0.txt" "$PKG/THIRD-PARTY-NOTICES.md" \
  "$PKG/LICENSE-OFL-EdoAccidentals.txt" "$SRC/"

cat > "$ROOT/SPECS/slooper.spec" <<EOF
# Prebuilt, already-stripped binary: no debuginfo/debugsource subpackages.
# rpm >= 4.20 (Fedora 42+) aborts on the empty debugsourcefiles.list the
# auto-generation produces for a binary with no DWARF (v346, found by the
# fedora:45 bump); older rpm tolerated it.
%global debug_package %{nil}
Name:           slooper
Version:        $RPMVER
Release:        $RPMREL%{?dist}
Summary:        Clip-based DAW with MIDI and keyboard control (JACK)
License:        MIT and GPL-2.0-only and OFL-1.1
URL:            https://github.com/actually-god/slooper
Source0:        slooper-%{version}-usr.tar.gz
Source1:        LICENSE
Source2:        LICENSE-GPL-2.0.txt
Source3:        THIRD-PARTY-NOTICES.md
Source4:        LICENSE-OFL-EdoAccidentals.txt
BuildArch:      x86_64

# Hard deps ride rpm's automatic requires (the binary's real NEEDED set).
# jack / Wayland / GL are dlopen'd at runtime -> weak deps only.
# The JACK line is the rpm mirror of the deb's
# "Recommends: pipewire-jack | libjack-jackd2-0": on Fedora exactly two
# packages provide libjack.so.0 (dnf repoquery --whatprovides, fc45,
# re-verified 2026-12-12; first verified fc40 2026-11-25) - the PipeWire JACK shim libs and jack2's server
# package. The previously shipped "pipewire-jack-libs" never existed in
# any Fedora release, and dnf skips unresolvable weak deps SILENTLY, so
# the v0.24.0 rpm pulled no JACK provider (t_590eb1f1).
Recommends:     (pipewire-jack-audio-connection-kit-libs or jack-audio-connection-kit)
Recommends:     libwayland-client.so.0()(64bit)
Recommends:     libEGL.so.1()(64bit)
Suggests:       rustc
Suggests:       ffmpeg

%description
slooper is a small clip-based DAW: drop audio from the asset rack onto a
metronome-defined timeline, record audio and MIDI takes that place
themselves, play built-in and hosted instruments, mix through live effect
chains, and export. Audio runs over JACK (PipeWire's JACK shim works out
of the box); slooper never spawns the server itself. Effects and script
synths are compiled at runtime, so install rustc to use them (suggested,
not required to start the app).

Built against the glibc 2.35 floor, so this package runs on Fedora 38+,
openSUSE Leap 15.5+, and anything newer. See docs/INSTALL.md.

%prep
%setup -q -c -T
tar -xzf %{SOURCE0}

%install
rm -rf %{buildroot}
install -d %{buildroot}/usr/bin %{buildroot}/usr/share/applications %{buildroot}/usr/share/pixmaps
install -m 755 usr/bin/slooper                   %{buildroot}/usr/bin/
install -m 644 usr/share/applications/slooper.desktop %{buildroot}/usr/share/applications/
install -m 644 usr/share/pixmaps/slooper.png      %{buildroot}/usr/share/pixmaps/
for s in $ICON_SIZES; do
  install -Dm644 usr/share/icons/hicolor/\${s}x\$s/apps/slooper.png \\
    %{buildroot}/usr/share/icons/hicolor/\${s}x\$s/apps/slooper.png
done
# t_2d1da517: GPL-2 notice + text must travel on-media with the binary
# v336: the OFL text for the bundled 24-EDO font subset rides along
install -d %{buildroot}%{_docdir}/slooper
install -m 644 %{SOURCE1} %{SOURCE2} %{SOURCE3} %{SOURCE4} %{buildroot}%{_docdir}/slooper/

%post
touch --no-create %{_datadir}/icons/hicolor &>/dev/null || :
gtk-update-icon-cache -q %{_datadir}/icons/hicolor &>/dev/null || :
update-desktop-database -q %{_datadir}/applications &>/dev/null || :

%postun
touch --no-create %{_datadir}/icons/hicolor &>/dev/null || :
gtk-update-icon-cache -q %{_datadir}/icons/hicolor &>/dev/null || :
update-desktop-database -q %{_datadir}/applications &>/dev/null || :

%files
%defattr(-,root,root,-)
/usr/bin/slooper
/usr/share/applications/slooper.desktop
/usr/share/pixmaps/slooper.png
/usr/share/icons/hicolor/*/apps/slooper.png
%doc %{_docdir}/slooper/LICENSE
%doc %{_docdir}/slooper/LICENSE-GPL-2.0.txt
%doc %{_docdir}/slooper/THIRD-PARTY-NOTICES.md
%doc %{_docdir}/slooper/LICENSE-OFL-EdoAccidentals.txt

%changelog
* $(date +'%a %b %d %Y') actually-god <actually-god@users.noreply.github.com> - $RPMVER-$RPMREL
- Release $RPMVER (see CHANGELOG.md upstream)
EOF

rpmbuild -bb "$ROOT/SPECS/slooper.spec" \
  --define "_topdir $ROOT" --define "_sourcedir $SRC" --quiet \
  | grep -v '^+' || true

BUILT="$(find "$ROOT/RPMS" -name 'slooper-*.x86_64.rpm' | head -1)"
[ -n "$BUILT" ] || { echo "FATAL: rpmbuild produced no rpm" >&2; exit 3; }
# self-check: rpm's own header reader agrees on name/version, and the
# payload actually contains the binary (verify the artifact, not the build)
test "$(rpm -qp --qf '%{NAME}-%{VERSION}' "$BUILT")" = "slooper-$RPMVER"
# Check a stored listing, never `rpm -qpl | grep -q`: grep -q quits at the
# match and pipefail turns the writer's closed pipe into a false "missing".
listing="$(rpm -qpl "$BUILT")"
grep -qx '/usr/bin/slooper' <<<"$listing" || { echo "FATAL: rpm payload missing /usr/bin/slooper" >&2; exit 4; }
for s in $ICON_SIZES; do
  grep -qx "/usr/share/icons/hicolor/${s}x$s/apps/slooper.png" <<<"$listing" || { echo "FATAL: rpm payload missing the ${s}px icon" >&2; exit 4; }
done
# t_2d1da517 license-disclosure assert: read the built payload
grep -q '/usr/share/doc/slooper/LICENSE-GPL-2.0.txt' <<<"$listing" || { echo "FATAL: rpm payload missing LICENSE-GPL-2.0.txt" >&2; exit 5; }
grep -q '/usr/share/doc/slooper/THIRD-PARTY-NOTICES.md' <<<"$listing" || { echo "FATAL: rpm payload missing THIRD-PARTY-NOTICES.md" >&2; exit 5; }
# v336 (t_76bb6854): the bundled font subset's OFL text must ride too
grep -q '/usr/share/doc/slooper/LICENSE-OFL-EdoAccidentals.txt' <<<"$listing" || { echo "FATAL: rpm payload missing LICENSE-OFL-EdoAccidentals.txt" >&2; exit 5; }
OUT="$(pwd)/$(basename "$BUILT")"
cp "$BUILT" "$OUT"
echo "$OUT"
