# Arch package

`PKGBUILD` builds `better-touchbar` for Arch Linux ARM (Asahi) and x86_64 (T2 Macs), so for
Omarchy too. It replaces the `tiny-dfr` package (same program, service and config paths) and adds
`tiny-dfr-config`, the polkit files and the Omarchy plugin.

```sh
cd packaging/arch
makepkg -si                                            # from GitHub's main
BETTER_TOUCHBAR_SOURCE="git+file://$PWD/../.." makepkg -si   # from this checkout's HEAD branch
```

The second line builds the branch checked out in this repository; add `#branch=<name>` to the
source for another one.

After installing:

```sh
systemctl --user enable --now tiny-dfr-volume.service   # volume level on the slider
better-touchbar-omarchy                                 # Touch Bar settings in the Omarchy bar
```

udev starts `tiny-dfr` when the Touch Bar appears, so it runs after a reboot (or
`sudo systemctl start tiny-dfr.service` now). `better-touchbar-omarchy` links the plugin from
`/usr/share/better-touchbar` into `~/.config/omarchy/plugins`, so an upgrade of the package reaches
it at the next start of the shell; `better-touchbar-omarchy --remove` takes it out again.

`/etc/tiny-dfr/config.toml` is not part of the package and stays as it is.

## Coming from a manual install

Files copied by hand (`omarchy/install.sh`, or `install` from the README) belong to no package,
and pacman refuses to overwrite them. Let it take them over, then remove the copies in `/etc`,
which would otherwise win over the package's files in `/usr/lib`:

```sh
sudo pacman -U --overwrite '/usr/bin/tiny-dfr*' --overwrite '/usr/share/tiny-dfr/*' \
    --overwrite '/usr/share/polkit-1/*/*better-touchbar*' better-touchbar-*.pkg.tar.*
sudo rm -f /etc/systemd/system/tiny-dfr.service /etc/systemd/user/tiny-dfr-volume.service \
    /etc/udev/rules.d/99-touchbar-seat.rules /etc/udev/rules.d/99-touchbar-tiny-dfr.rules \
    /etc/tmpfiles.d/tiny-dfr.conf
sudo systemctl daemon-reload && sudo udevadm control --reload
```
