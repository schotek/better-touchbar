#!/bin/sh
# Installs the Touch Bar settings for Omarchy: the daemon and its
# tiny-dfr-config helper, the polkit files that let the panel use the
# helper, and the shell plugin, which it puts on the bar.
#
#   omarchy/install.sh            everything
#   omarchy/install.sh plugin     only the plugin (after changing its QML)
set -eu

repo=$(cd "$(dirname "$0")/.." && pwd)
plugin_dir="$HOME/.config/omarchy/plugins/schotek.touchbar"

install_plugin() {
    # A copy, not a link: the shell watches the plugins folder itself, and a
    # linked plugin's changes are not picked up.
    updating=false
    [ -d "$plugin_dir" ] && updating=true
    rm -rf "$plugin_dir"
    mkdir -p "$(dirname "$plugin_dir")"
    cp -r "$repo/omarchy/schotek.touchbar" "$plugin_dir"
    if ! grep -q '"schotek.touchbar"' "$HOME/.config/omarchy/shell.json" 2>/dev/null; then
        omarchy bar put schotek.touchbar --section right
    fi
    # The shell adds a new plugin by itself, but does not always swap a
    # running one for its new code.
    if $updating; then
        omarchy-restart-shell >/dev/null 2>&1 || true
    fi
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
echo "Done. The Touch Bar icon is on the right of the bar."
