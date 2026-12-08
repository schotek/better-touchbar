#!/bin/sh
# Installs the Touch Bar settings for Omarchy from this checkout, for
# development (packaging/arch has the package for everyone else): the daemon
# and its tiny-dfr-config helper, the polkit files that let the panel use
# the helper, and the shell plugin, which it puts on the bar.
#
#   omarchy/install.sh            everything
#   omarchy/install.sh plugin     only the plugin (after changing its QML)
set -eu

repo=$(cd "$(dirname "$0")/.." && pwd)

# A copy, not the link the package makes: a change to the QML then reaches
# the shell with the next run of this script.
install_plugin() {
    "$repo/bin/better-touchbar-omarchy" "$repo/omarchy/schotek.touchbar"
}

if [ "${1:-}" = plugin ]; then
    install_plugin
    exit 0
fi

cargo build --release --manifest-path "$repo/Cargo.toml"

sudo install -Dm755 "$repo/target/release/tiny-dfr" /usr/bin/tiny-dfr
sudo install -Dm755 "$repo/target/release/tiny-dfr-config" /usr/bin/tiny-dfr-config
sudo install -Dm644 "$repo/share/polkit-1/actions/cz.schotek.better-touchbar.policy" \
    /usr/share/polkit-1/actions/cz.schotek.better-touchbar.policy
sudo install -Dm644 "$repo/share/polkit-1/rules.d/50-better-touchbar.rules" \
    /usr/share/polkit-1/rules.d/50-better-touchbar.rules
sudo systemctl restart tiny-dfr.service

install_plugin
