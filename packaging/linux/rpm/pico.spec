Name:           pico
Version:        0.1.0
Release:        1%{?dist}
Summary:        Pico local-first privacy-conscious desktop voice assistant
License:        GPL-3.0-only
URL:            https://github.com/tirthsaraiya29/Pico
ExclusiveArch:  x86_64 aarch64

Requires:       glibc
Recommends:     pipewire pipewire-utils xdotool wmctrl libnotify

%description
Pico is a native Rust personal desktop voice assistant featuring deterministic
command routing, verified tool execution, focus-safe Halo overlay, and strict
microphone privacy controls.

%install
mkdir -p %{buildroot}%{_bindir}
mkdir -p %{buildroot}%{_datadir}/applications
mkdir -p %{buildroot}%{_datadir}/icons/hicolor/scalable/apps
mkdir -p %{buildroot}%{_userunitdir}
mkdir -p %{buildroot}%{_sysconfdir}/xdg/autostart
install -m 0755 target/release/pico %{buildroot}%{_bindir}/pico
install -m 0755 target/release/pico-gui %{buildroot}%{_bindir}/pico-gui
install -m 0644 packaging/linux/pico.desktop %{buildroot}%{_datadir}/applications/pico.desktop
install -m 0644 packaging/linux/pico.svg %{buildroot}%{_datadir}/icons/hicolor/scalable/apps/pico.svg
install -m 0644 packaging/linux/pico.desktop %{buildroot}%{_sysconfdir}/xdg/autostart/pico.desktop
install -m 0644 packaging/linux/pico-system.service %{buildroot}%{_userunitdir}/pico.service

%files
%{_bindir}/pico
%{_bindir}/pico-gui
%{_datadir}/applications/pico.desktop
%{_datadir}/icons/hicolor/scalable/apps/pico.svg
%{_sysconfdir}/xdg/autostart/pico.desktop
%{_userunitdir}/pico.service
