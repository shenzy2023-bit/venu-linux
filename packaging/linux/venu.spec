Name:           venu
Version:        0.6.1
Release:        1%{?dist}
Summary:        Floating dynamic notch for KDE Plasma Wayland

License:        MIT
URL:            https://github.com/imnakul/venu---Dynamic-Notch-for-Windows
Source0:        %{name}-%{version}.tar.gz

BuildRequires:  cargo >= 1.88
BuildRequires:  rust >= 1.88
BuildRequires:  gcc
BuildRequires:  pkgconf-pkg-config
BuildRequires:  wayland-devel
BuildRequires:  libxkbcommon-devel
BuildRequires:  dbus-devel
BuildRequires:  openssl-devel
BuildRequires:  systemd-rpm-macros

%{?systemd_requires}
Requires:       libwayland-client
Requires:       libwayland-egl
Requires:       libwayland-cursor
Requires:       libxkbcommon
Requires:       dbus-libs
Recommends:     wl-clipboard
Recommends:     xdg-utils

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

%install
install -Dm0755 target/release/venu %{buildroot}%{_bindir}/venu
install -Dm0644 packaging/linux/venu.png %{buildroot}%{_datadir}/icons/hicolor/256x256/apps/venu.png
install -Dm0644 packaging/linux/venu.desktop %{buildroot}%{_datadir}/applications/venu.desktop
install -Dm0644 packaging/linux/venu.service %{buildroot}%{_userunitdir}/venu.service
sed -i 's|ExecStart=%h/.local/bin/venu|ExecStart=%{_bindir}/venu|' %{buildroot}%{_userunitdir}/venu.service

install -d %{buildroot}%{_datadir}/venu/hooks
install -m0755 scripts/notch-hooks/*.sh %{buildroot}%{_datadir}/venu/hooks/

%post
%systemd_user_post venu.service

%preun
%systemd_user_preun venu.service

%files
%license LICENSE
%doc README.md CHANGELOG.md
%{_bindir}/venu
%{_datadir}/icons/hicolor/256x256/apps/venu.png
%{_datadir}/applications/venu.desktop
%{_userunitdir}/venu.service
%dir %{_datadir}/venu
%dir %{_datadir}/venu/hooks
%{_datadir}/venu/hooks/*.sh

%changelog
* Fri Nov 20 2026 Venu Linux Contributors - 0.6.1-1
- Fedora 44 KDE Plasma 6 Wayland release (v0.6.1-linux.1)
