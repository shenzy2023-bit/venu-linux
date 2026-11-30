Name:           venu
Version:        0.6.1
Release:        1%{?dist}
Summary:        Floating dynamic notch for KDE Plasma Wayland

License:        MIT
URL:            https://github.com/imnakul/venu---Dynamic-Notch-for-Windows
Source0:        %{name}-%{version}.tar.gz

BuildRequires:  cargo >= 1.89
BuildRequires:  rust >= 1.89
BuildRequires:  gcc
BuildRequires:  clang
BuildRequires:  git
BuildRequires:  pkgconf-pkg-config
BuildRequires:  wayland-devel
BuildRequires:  libxkbcommon-devel
BuildRequires:  dbus-devel
BuildRequires:  openssl-devel
BuildRequires:  systemd-rpm-macros

%{?systemd_requires}
# The icons below are installed into the shared hicolor theme, which owns the
# index.theme that makes them resolvable.
Requires:       hicolor-icon-theme
Requires:       libwayland-client
Requires:       libwayland-egl
Requires:       libwayland-cursor
Requires:       libxkbcommon
Requires:       dbus-libs
# Clipboard history and shelf "open with" are core features, not extras:
# without them those panels silently do nothing.
Requires:       wl-clipboard
Requires:       xdg-utils

%description
Venu is a floating dynamic notch for KDE Plasma 6 Wayland, ported from
imnakul/venu---Dynamic-Notch-for-Windows with full feature parity:
animated pill/notch layouts, backdrop blur, MPRIS2 media, notifications,
focus timer, system stats, quick toggles, shelf, clipboard history,
developer webhook & CLI hooks, and an interactive settings window.

%prep
%autosetup -n %{name}-%{version}

%build
export CARGO_HOME="${CARGO_HOME:-${HOME}/.cargo}"
export RUSTFLAGS="-D warnings -Cdebuginfo=2 -Cstrip=none"
cargo build --release --offline -p venu

%check
export CARGO_HOME="${CARGO_HOME:-${HOME}/.cargo}"
export RUSTFLAGS="-D warnings"
cargo test --release --offline --workspace

# The metainfo file is what Discover/AppCenter read, so a malformed file would
# ship silently. Intentionally not a BuildRequires: validation is a quality
# gate that must not break a rebuild on a host without appstreamcli.
if command -v appstreamcli >/dev/null 2>&1; then
    appstreamcli validate --no-net packaging/linux/venu.metainfo.xml
else
    echo "appstreamcli not installed; skipping AppStream metadata validation" >&2
fi

%install
install -Dm0755 target/release/venu %{buildroot}%{_bindir}/venu
# venu.png is a 512x512 source bitmap; install it at its real size so icon
# caches and HiDPI lookups do not have to guess a wrong nominal dimension.
install -Dm0644 packaging/linux/venu.png %{buildroot}%{_datadir}/icons/hicolor/512x512/apps/venu.png
# Mirror install.sh's ICON_SIZES by downscaling the 512x512 source into the
# smaller hicolor buckets. ImageMagick is intentionally NOT a BuildRequires:
# if neither 'magick' nor 'convert' is on the build host (offline/minimal
# mock, minimal container) the build still succeeds and ships the single
# 512x512 icon, which the compositor scales down. %files globs the bucket so
# both cases package cleanly.
ICON_TOOL=""
if command -v magick >/dev/null 2>&1; then
    ICON_TOOL="magick"
elif command -v convert >/dev/null 2>&1; then
    ICON_TOOL="convert"
fi
if [ -n "${ICON_TOOL}" ]; then
    for size in 256 128 64 48 32; do
        install -d %{buildroot}%{_datadir}/icons/hicolor/${size}x${size}/apps
        # -resize preserves the aspect ratio; venu.png is square so it is exact.
        "${ICON_TOOL}" packaging/linux/venu.png -resize ${size}x${size} \
            %{buildroot}%{_datadir}/icons/hicolor/${size}x${size}/apps/venu.png
    done
else
    echo "ImageMagick not found; shipping only the 512x512 icon" >&2
fi
install -Dm0644 packaging/linux/venu.desktop %{buildroot}%{_datadir}/applications/venu.desktop
install -Dm0644 packaging/linux/venu.metainfo.xml %{buildroot}%{_metainfodir}/venu.metainfo.xml
install -Dm0644 packaging/linux/venu.service %{buildroot}%{_userunitdir}/venu.service
sed -i 's|ExecStart=%h/.local/bin/venu|ExecStart=%{_bindir}/venu|' %{buildroot}%{_userunitdir}/venu.service

install -d %{buildroot}%{_datadir}/venu/hooks
install -m0755 scripts/notch-hooks/*.sh %{buildroot}%{_datadir}/venu/hooks/

%post
%systemd_user_post venu.service
if command -v update-desktop-database >/dev/null 2>&1; then
    update-desktop-database %{_datadir}/applications >/dev/null 2>&1 || :
fi
if command -v gtk-update-icon-cache >/dev/null 2>&1 && [ -f %{_datadir}/icons/hicolor/index.theme ]; then
    gtk-update-icon-cache -q -t %{_datadir}/icons/hicolor >/dev/null 2>&1 || :
fi
# kbuildsycoca6 is a per-user tool; it is intentionally not run from the
# system scriptlet (it would create root-owned cache files in a user session).

%postun
if command -v update-desktop-database >/dev/null 2>&1; then
    update-desktop-database %{_datadir}/applications >/dev/null 2>&1 || :
fi
if command -v gtk-update-icon-cache >/dev/null 2>&1 && [ -f %{_datadir}/icons/hicolor/index.theme ]; then
    gtk-update-icon-cache -q -t %{_datadir}/icons/hicolor >/dev/null 2>&1 || :
fi

%preun
%systemd_user_preun venu.service

%files
%license LICENSE
%doc README.md CHANGELOG.md
%{_bindir}/venu
# Wildcarded size bucket: full builds ship 512/256/128/64/48/32, minimal
# builds ship only 512x512, and the file list is valid for both.
%{_datadir}/icons/hicolor/*/apps/venu.png
%{_datadir}/applications/venu.desktop
%{_metainfodir}/venu.metainfo.xml
%{_userunitdir}/venu.service
%dir %{_datadir}/venu
%dir %{_datadir}/venu/hooks
%{_datadir}/venu/hooks/*.sh

%changelog
* Fri Nov 20 2026 Venu Linux Contributors - 0.6.1-1
- Fedora 44 KDE Plasma 6 Wayland release (v0.6.1-linux.1)
