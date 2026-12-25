# Arch package

`PKGBUILD` builds `better-touchbar` for Arch Linux ARM (Asahi) and x86_64 (T2 Macs), and so for
Omarchy. It replaces the `tiny-dfr` package (same program, service and configuration paths) and
adds `tiny-dfr-config`, the polkit files and the Omarchy plugin.

## Installing a release

Each [release](https://github.com/schotek/better-touchbar/releases) has a package for both
architectures: `aarch64` for Apple Silicon Macs (Asahi), `x86_64` for Intel Macs with a T2 chip.

```sh
sudo pacman -U better-touchbar-<version>-<arch>.pkg.tar.*
```

The packages are not signed; pacman installs a local file without a signature.

## Building and installing

Needs `base-devel`, `git` and `cargo` (or `rust`).

```sh
cd packaging/arch
makepkg -si
```

That builds GitHub's `main`. To build this checkout instead (its checked-out branch, committed
changes only; add `#branch=<name>` for another branch):

```sh
BETTER_TOUCHBAR_SOURCE="git+file://$PWD/../.." makepkg -si
```

`makepkg -s` builds without installing; `sudo pacman -U better-touchbar-*.pkg.tar.*` installs the
result, on this machine or another one of the same architecture.

After installing:

```sh
sudo systemctl start tiny-dfr.service                   # or reboot: udev starts it with the Touch Bar
systemctl --user enable --now tiny-dfr-volume.service   # volume level on the slider
better-touchbar-omarchy                                 # on Omarchy: settings in the bar
```

`/etc/tiny-dfr/config.toml` is not part of the package: an existing one stays as it is, and
without one the defaults in `/usr/share/tiny-dfr/config.toml` apply.

A release, for example `v0.4.0`, builds with its plain version as the package version:

```sh
BETTER_TOUCHBAR_SOURCE="git+https://github.com/schotek/better-touchbar.git#tag=v0.4.0" makepkg -si
```

## Updating

Run `makepkg -si` again: it builds the newest `main`, and the version (`0.3.8.r<commits>.g<hash>`)
goes up with every commit. The upgrade restarts `tiny-dfr`; run `omarchy-restart-shell` for the new
plugin.

## Removing

```sh
better-touchbar-omarchy --remove   # as each user who added the plugin
sudo pacman -R better-touchbar
```

`/etc/tiny-dfr/config.toml` stays; delete it by hand if it is not wanted.

## What goes where

| Path | What |
|------|------|
| `/usr/bin/tiny-dfr` | the daemon |
| `/usr/bin/tiny-dfr-config` | reads and safely changes the configuration |
| `/usr/bin/tiny-dfr-volume` | publishes the volume level for the slider (user service) |
| `/usr/bin/tiny-dfr-font` | publishes the desktop's font for the labels (user service) |
| `/usr/bin/better-touchbar-omarchy` | adds the plugin to a user's Omarchy shell |
| `/usr/share/tiny-dfr/` | icons and the default `config.toml` |
| `/usr/lib/systemd/system/tiny-dfr.service` | the daemon's service, started by udev |
| `/usr/lib/systemd/system/systemd-backlight@…` | masks systemd's handling of the Touch Bar backlight |
| `/usr/lib/systemd/user/tiny-dfr-volume.service` | the volume helper's service |
| `/usr/lib/systemd/user/tiny-dfr-font.service`, `tiny-dfr-font.path` | the font helper's service, and the watch that runs it after a change |
| `/usr/lib/udev/rules.d/99-touchbar-*.rules` | finds the Touch Bar and starts the daemon |
| `/usr/lib/tmpfiles.d/tiny-dfr.conf` | creates `/run/tiny-dfr` for the volume level and the font |
| `/usr/share/polkit-1/` | lets `wheel` run `tiny-dfr-config` without a password |
| `/usr/share/better-touchbar/omarchy/` | the Omarchy plugin |

## Coming from a manual install

Files copied by hand (`omarchy/install.sh`, or the table in the main README) belong to no package,
and pacman refuses to overwrite them. Let it take them over, then remove the copies in `/etc`,
which would otherwise win over the package's files in `/usr/lib`:

```sh
sudo pacman -U --overwrite '/usr/bin/tiny-dfr*' --overwrite '/usr/share/tiny-dfr/*' \
    --overwrite '/usr/share/polkit-1/*/*better-touchbar*' better-touchbar-*.pkg.tar.*
sudo rm -f /etc/systemd/system/tiny-dfr.service /etc/systemd/user/tiny-dfr-volume.service \
    /etc/udev/rules.d/99-touchbar-seat.rules /etc/udev/rules.d/99-touchbar-tiny-dfr.rules \
    /etc/tmpfiles.d/tiny-dfr.conf
sudo systemctl daemon-reload && sudo udevadm control --reload
systemctl --user reenable tiny-dfr-volume.service   # its link pointed to the removed copy
better-touchbar-omarchy    # replaces a copied plugin with the package's
```

`/etc/tiny-dfr/config.toml` is yours and stays. From the `tiny-dfr` package instead, plain
`sudo pacman -U better-touchbar-*.pkg.tar.*` replaces it.

## Making a release

1. Set the new version in `Cargo.toml` (and `pkgver` in the `PKGBUILD`), run `cargo build` so
   `Cargo.lock` follows, and merge that to `main`.
2. Tag `main` and push the tag:
   `git tag -a v0.4.0 -m "Better Touchbar 0.4.0" && git push origin v0.4.0`
3. Build the aarch64 package on an Apple Silicon Mac from that tag:
   `BETTER_TOUCHBAR_SOURCE="git+file://$PWD/../..#tag=v0.4.0" makepkg -f`
4. Publish the release with it:
   `gh release create v0.4.0 better-touchbar-0.4.0-1-aarch64.pkg.tar.* --title "Better Touchbar 0.4.0" --notes-file notes.md`
5. Publishing starts `.github/workflows/release.yml`, which builds the x86_64 package in an Arch
   Linux container and attaches it to the release. It can also be started by hand for a tag
   (*Actions › Release packages › Run workflow*).
