import QtQuick
import Quickshell.Io
import qs.Commons
import qs.Commons as Commons
import qs.Ui
import "Model.js" as Model

// Touch Bar settings in the bar: an icon whose card switches the everyday
// settings at once, and turns into a layout editor for the buttons.
//
// The daemon runs as root and reads /etc/tiny-dfr/config.toml, so every
// change goes through tiny-dfr-config under pkexec, which checks it before
// it writes. The daemon notices the write and reloads; nothing restarts.
Panel {
  id: root
  moduleName: "schotek.touchbar"
  ipcTarget: "schotek.touchbar"
  // Its own IPC handler, for `edit` beside open/close/toggle.
  manageIpc: false

  Translations { id: strings; directory: Qt.resolvedUrl("i18n") }

  implicitWidth: button.implicitWidth
  implicitHeight: button.implicitHeight

  // ---- State read from tiny-dfr-config ----
  property var config: null
  property var icons: ({})
  property string loadError: ""
  property string writeError: ""
  property string serviceState: ""
  property bool helperMissing: false
  property string version: ""
  readonly property string projectUrl: "https://github.com/schotek/better-touchbar"

  // Set when a write fails, so following the theme does not retry it in a
  // loop; opening the panel again clears it.
  property bool writeFailed: false

  // Changes waiting for the running write, merged into one.
  property var pendingPatch: null

  // ---- The layout editor ----
  property bool editing: false
  property string editLayer: "MediaLayerKeys"
  property var draft: null
  property int selected: 0
  property bool editingText: false
  property real liveBrightness: -1

  readonly property bool ready: config !== null
  readonly property bool running: serviceState === "active"
  readonly property bool mediaDefault: ready && config.MediaLayerDefault === true
  readonly property string defaultLayerKey: mediaDefault ? "MediaLayerKeys" : "PrimaryLayerKeys"
  readonly property bool themed: setting("themeColors", false) === true
  readonly property var themeColorSet: Model.themeColors(Commons.Color.background, Commons.Color.foreground, Commons.Color.accent)

  readonly property color tbButton: ready && Model.validColor(config.ButtonColor) ? config.ButtonColor : "#333333"
  readonly property color tbActive: ready && Model.validColor(config.ButtonActiveColor) ? config.ButtonActiveColor : "#666666"
  readonly property color tbText: ready && Model.validColor(config.TextColor) ? config.TextColor : "#ffffff"

  readonly property var draftButtons: draft ? draft[editLayer] : []
  readonly property var current: draftButtons.length > 0 ? draftButtons[Math.min(selected, draftButtons.length - 1)] : null
  readonly property string currentKind: Model.kindOf(current)
  readonly property bool dirty: editing && ready && draft !== null && (
    !Model.same(draft.PrimaryLayerKeys, config.PrimaryLayerKeys)
    || !Model.same(draft.MediaLayerKeys, config.MediaLayerKeys)
    || Number(draft.DoublePressSwitchLayers) !== Number(config.DoublePressSwitchLayers || 0))

  readonly property color fg: bar ? bar.foreground : Commons.Color.foreground
  readonly property string family: bar ? bar.fontFamily : Style.font.family

  function open() {
    root.writeError = ""
    root.writeFailed = false
    load()
    checkService()
    root.controller.show()
  }

  function close() {
    root.editingText = false
    root.controller.hide()
  }

  // ---- tiny-dfr-config ----
  function load() {
    if (getProc.running) return
    getProc.running = true
  }

  function checkService() {
    if (!statusProc.running) statusProc.running = true
  }

  // Applied to what the panel shows straight away, then written. A write
  // that fails reloads the file, which puts the old value back.
  function write(patch) {
    if (!root.ready) return
    var next = Model.clone(root.config)
    var queued = root.pendingPatch ? root.pendingPatch : {}
    for (var key in patch) {
      queued[key] = patch[key]
      if (patch[key] === null) delete next[key]
      else next[key] = patch[key]
    }
    root.config = next
    root.pendingPatch = queued
    root.writeError = ""
    flush()
  }

  function flush() {
    if (setProc.running || root.pendingPatch === null) return
    setProc.command = ["pkexec", "/usr/bin/tiny-dfr-config", "set", JSON.stringify(root.pendingPatch)]
    root.pendingPatch = null
    setProc.running = true
  }

  function syncThemeColors() {
    if (!root.themed || !root.ready || root.writeFailed) return
    var patch = Model.colorPatch(root.config, root.themeColorSet)
    if (patch) write(patch)
  }

  onThemeColorSetChanged: syncThemeColors()
  onThemedChanged: syncThemeColors()

  function setThemed(on) {
    var entry = { id: root.moduleName }
    for (var key in root.settings) if (key !== "id") entry[key] = root.settings[key]
    entry.themeColors = on
    root.settings = entry
    if (root.bar && root.bar.shell && typeof root.bar.shell.updateEntryInline === "function")
      root.bar.shell.updateEntryInline(root.moduleName, entry)
    // Back to the daemon's own colours when the theme lets go of them.
    if (!on) write({ ButtonColor: null, ButtonActiveColor: null, TextColor: null })
  }

  // The daemon cannot see the desktop's font; a helper in the session tells it.
  function setSystemFont(on) {
    fontProc.command = ["systemctl", "--user", on ? "enable" : "disable", "--now", "tiny-dfr-font.service", "tiny-dfr-font.path"]
    fontProc.running = true
    write({ SystemFont: on })
  }

  function toggleDefaultLayer() {
    if (root.ready) write({ MediaLayerDefault: !root.mediaDefault })
  }

  // ---- Editor ----
  function startEditing() {
    if (!root.ready) return
    if (root.draft === null) {
      root.draft = {
        PrimaryLayerKeys: Model.clone(root.config.PrimaryLayerKeys || []),
        MediaLayerKeys: Model.clone(root.config.MediaLayerKeys || []),
        DoublePressSwitchLayers: Number(root.config.DoublePressSwitchLayers || 0)
      }
      root.editLayer = root.defaultLayerKey
      root.selected = 0
    }
    root.editing = true
  }

  function stopEditing() {
    root.editing = false
    root.editingText = false
  }

  function revert() {
    root.draft = null
    startEditing()
  }

  function save() {
    if (!root.dirty) return
    write({
      PrimaryLayerKeys: root.draft.PrimaryLayerKeys.map(Model.ordered),
      MediaLayerKeys: root.draft.MediaLayerKeys.map(Model.ordered),
      DoublePressSwitchLayers: Number(root.draft.DoublePressSwitchLayers)
    })
  }

  // fn(list) changes the layer in place and may return the new selection.
  function editLayerList(fn) {
    var next = Model.clone(root.draft)
    var list = next[root.editLayer]
    var selection = fn(list, Math.min(root.selected, list.length - 1))
    root.draft = next
    if (selection !== undefined) root.selected = Math.max(0, Math.min(list.length - 1, selection))
  }

  function editCurrent(fn) {
    editLayerList(function(list, i) { if (i >= 0) list[i] = fn(list[i]) || list[i] })
  }

  function setField(key, value) {
    editCurrent(function(b) {
      if (value === undefined || value === "") delete b[key]
      else b[key] = value
      return b
    })
  }

  function addButton(kind) {
    editLayerList(function(list, i) { list.splice(i + 1, 0, Model.newButton(kind)); return i + 1 })
  }

  function addPreset(name) {
    editLayerList(function(list, i) { list.splice(i + 1, 0, Model.newPreset(name)); return i + 1 })
  }

  function moveCurrent(delta) {
    editLayerList(function(list, i) {
      var j = i + delta
      if (i < 0 || j < 0 || j >= list.length) return i
      var b = list.splice(i, 1)[0]
      list.splice(j, 0, b)
      return j
    })
  }

  function removeCurrent() {
    // The daemon needs at least one button in a layer.
    editLayerList(function(list, i) { if (list.length > 1 && i >= 0) list.splice(i, 1); return i - 1 })
  }

  function stepStretch(delta) {
    editCurrent(function(b) {
      var s = Math.max(1, Math.min(8, Model.stretchOf(b) + delta))
      if (s === 1) delete b.Stretch
      else b.Stretch = s
      return b
    })
  }

  function selectStep(delta) {
    root.selected = Math.max(0, Math.min(root.draftButtons.length - 1, root.selected + delta))
  }

  function focusKeys() {
    if (panel.loadedContent) panel.loadedContent.forceActiveFocus()
  }

  function kindLabel(kind) { return strings.t("kind." + kind) }

  Process {
    id: getProc
    // 127 when the helper is not installed, so the panel can say so.
    command: ["sh", "-c", "command -v tiny-dfr-config >/dev/null || exit 127; exec tiny-dfr-config get"]
    stdout: StdioCollector {
      id: getOut
      waitForEnd: true
    }
    stderr: StdioCollector { id: getErr; waitForEnd: true }
    onExited: function(code) {
      if (code !== 0) {
        root.helperMissing = code === 127
        root.loadError = String(getErr.text || "").trim()
        return
      }
      try {
        var data = JSON.parse(getOut.text)
        root.helperMissing = false
        root.loadError = ""
        root.icons = data.icons || {}
        root.version = String(data.version || "")
        root.config = data.config || {}
        root.syncThemeColors()
      } catch (e) {
        root.loadError = String(e)
      }
    }
  }

  Process {
    id: setProc
    stderr: StdioCollector { id: setErr; waitForEnd: true }
    onExited: function(code) {
      if (code !== 0) {
        var message = String(setErr.text || "").trim()
        // 126/127 are pkexec's own: the dialog was dismissed or not allowed.
        root.writeError = code === 126 || code === 127 ? strings.t("error.denied") : (message || strings.t("error.write"))
        root.pendingPatch = null
        root.writeFailed = true
        root.load()
        return
      }
      if (root.pendingPatch !== null) root.flush()
      else root.load()
    }
  }

  Process {
    id: statusProc
    command: ["systemctl", "is-active", "tiny-dfr.service"]
    stdout: StdioCollector {
      waitForEnd: true
      onStreamFinished: root.serviceState = String(text || "").trim()
    }
  }

  Process {
    id: fontProc
    onExited: function(code) { if (code !== 0) root.writeError = strings.t("error.font") }
  }

  Process {
    id: restartProc
    command: ["pkexec", "/usr/bin/tiny-dfr-config", "restart"]
    onExited: function(code) {
      if (code !== 0) root.writeError = strings.t("error.restart")
      root.checkService()
    }
  }

  Component.onCompleted: {
    load()
    checkService()
  }

  ShellIpc {
    target: "schotek.touchbar"
    function open(): void { root.open() }
    function close(): void { root.close() }
    function show(): void { root.open() }
    function hide(): void { root.close() }
    function toggle(): void { root.toggle() }
    // Opens straight into the layout editor.
    function edit(): void {
      root.open()
      editWhenLoaded.restart()
    }
  }

  // The editor needs the configuration, which `open` has just asked for.
  Timer {
    id: editWhenLoaded
    interval: 50
    repeat: true
    property int tries: 0
    onTriggered: {
      if (root.ready) { stop(); tries = 0; root.startEditing() }
      else if (++tries > 40) { stop(); tries = 0 }
    }
  }

  BarIconButton {
    id: button
    anchors.fill: parent
    bar: root.bar
    text: "\u{F12A8}"
    // A stopped daemon is the one thing worth the urgent colour.
    active: root.serviceState !== "" && !root.running
    tooltipText: !root.ready ? strings.t("title")
      : strings.t("tooltip").arg(root.mediaDefault ? strings.t("layer.media") : strings.t("layer.primary"))
    onPressed: function(b) {
      if (b === Qt.RightButton) root.toggleDefaultLayer()
      else root.toggle()
    }
  }

  KeyboardPanel {
    id: panel
    anchorItem: button
    owner: root
    bar: root.bar
    open: root.opened
    focusTarget: panel.loadedContent
    contentWidth: panel.fittedContentWidth(Style.space(root.editing ? 820 : 380))
    contentHeight: panel.fittedContentHeight(panel.loadedContentHeight)

    content: PanelKeyCatcher {
      id: keys
      anchors.fill: parent
      implicitHeight: column.implicitHeight
      blocked: root.editingText
      reorderableSideways: root.editing

      onCloseRequested: root.editing ? root.stopEditing() : root.close()
      onTabRequested: function(direction) { if (!root.editing) root.switchPanel(direction) }
      onMoveRequested: function(dx, dy) { if (root.editing && dx !== 0) root.selectStep(dx) }
      onReorderSidewaysRequested: function(dx) { root.moveCurrent(dx) }
      onDeleteRequested: if (root.editing) root.removeCurrent()
      onTextKey: function(t, modifiers) {
        if (!root.editing) return
        if (t === "\u0013" || ((modifiers & Qt.ControlModifier) && t.toLowerCase() === "s")) root.save()
        else if (t === "+" || t === "=") root.stepStretch(1)
        else if (t === "-") root.stepStretch(-1)
      }

      Column {
        id: column
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.top: parent.top
        spacing: Style.space(14)

        // ---------- Hero ----------
        Item {
          width: parent.width
          implicitHeight: Math.max(heroIcon.implicitHeight, heroLabels.implicitHeight)

          Text {
            id: heroIcon
            textFormat: Text.PlainText
            text: "\u{F12A8}"
            color: root.fg
            font.family: root.family
            font.pixelSize: Style.font.display
            anchors.left: parent.left
            anchors.verticalCenter: parent.verticalCenter
          }

          Column {
            id: heroLabels
            anchors.left: heroIcon.right
            anchors.leftMargin: Style.heroTitleInset(heroIcon.width)
            anchors.right: root.editing ? heroActions.left : parent.right
            anchors.verticalCenter: parent.verticalCenter
            spacing: Style.space(2)

            PlainLabel {
              text: root.editing ? strings.t("editor.title") : strings.t("title")
              font.pixelSize: Style.font.title
              font.bold: true
              width: parent.width
            }
            PlainLabel {
              text: (root.serviceState === "" ? "…" : (root.running ? strings.t("status.running") : strings.t("status.stopped"))).toUpperCase()
              color: root.running || root.serviceState === "" ? Qt.darker(root.fg, 1.4) : Commons.Color.urgent
              font.pixelSize: Style.font.caption
              font.bold: true
              font.letterSpacing: 1.2
              width: parent.width
            }
          }

          Row {
            id: heroActions
            anchors.right: parent.right
            anchors.verticalCenter: parent.verticalCenter
            spacing: Style.space(6)
            visible: root.editing

            Button {
              text: strings.t("editor.back")
              iconText: "\u{F004D}"
              foreground: root.fg
              fontFamily: root.family
              bordered: true
              onClicked: root.stopEditing()
            }
            Button {
              text: strings.t("editor.revert")
              foreground: root.fg
              fontFamily: root.family
              bordered: true
              opacity: root.dirty ? 1 : 0.4
              onClicked: if (root.dirty) root.revert()
            }
            Button {
              text: root.dirty ? strings.t("editor.save") : strings.t("editor.saved")
              foreground: root.fg
              fontFamily: root.family
              bordered: true
              active: root.dirty
              onClicked: root.save()
            }
          }
        }

        // ---------- Problems ----------
        PlainLabel {
          visible: text !== ""
          width: parent.width
          wrapMode: Text.Wrap
          color: Commons.Color.urgent
          text: root.helperMissing ? strings.t("error.missing")
            : (root.writeError !== "" ? root.writeError : root.loadError)
        }

        // ================= Quick settings =================
        Column {
          visible: !root.editing && root.ready
          width: parent.width
          spacing: Style.space(14)

          TouchBarStrip {
            width: parent.width
            height: Style.space(30)
            buttons: root.ready ? (root.config[root.defaultLayerKey] || []) : []
            icons: root.icons
            outlines: root.ready && root.config.ShowButtonOutlines !== false
            buttonColor: root.tbButton
            textColor: root.tbText
            fontFamily: root.family
          }

          SettingRow {
            label: strings.t("layer.default")
            ButtonGroup {
              anchors.right: parent.right
              anchors.verticalCenter: parent.verticalCenter
              options: [{ value: "MediaLayerKeys", label: strings.t("layer.media") }, { value: "PrimaryLayerKeys", label: strings.t("layer.primary") }]
              value: root.defaultLayerKey
              foreground: root.fg
              fontFamily: root.family
              onChanged: function(v) { root.write({ MediaLayerDefault: v === "MediaLayerKeys" }) }
            }
          }

          PanelSeparator { foreground: root.fg }

          PanelSectionHeader {
            text: strings.t("section.display")
            foreground: root.fg
            fontFamily: root.family
          }

          ToggleRow {
            label: strings.t("setting.outlines")
            checked: root.ready && root.config.ShowButtonOutlines !== false
            onToggled: root.write({ ShowButtonOutlines: !checked })
          }
          ToggleRow {
            label: strings.t("setting.adaptive")
            checked: root.ready && root.config.AdaptiveBrightness !== false
            onToggled: root.write({ AdaptiveBrightness: !checked })
          }
          ToggleRow {
            label: strings.t("setting.pixelShift")
            checked: root.ready && root.config.EnablePixelShift === true
            onToggled: root.write({ EnablePixelShift: !checked })
          }

          SettingRow {
            label: (root.ready && root.config.AdaptiveBrightness !== false ? strings.t("setting.maxBrightness") : strings.t("setting.brightness"))
              + "  " + Commons.I18n.formatNumber(Math.round(brightness.liveValue / 2.55)) + "%"
            labelShare: 0.53
            PanelSlider {
              id: brightness
              anchors.right: parent.right
              anchors.verticalCenter: parent.verticalCenter
              width: parent.width * 0.45
              height: Style.space(20)
              bar: root.bar
              minimum: 0
              maximum: 255
              step: 1
              integer: true
              value: root.ready ? Number(root.config.ActiveBrightness === undefined ? 128 : root.config.ActiveBrightness) : 128
              onReleased: function(v) { root.write({ ActiveBrightness: Math.round(v) }) }
            }
          }

          PanelSeparator { foreground: root.fg }

          ToggleRow {
            label: strings.t("setting.systemFont")
            checked: root.ready && root.config.SystemFont === true
            onToggled: if (root.ready && !fontProc.running) root.setSystemFont(!checked)
          }
          ToggleRow {
            label: strings.t("setting.themeColors")
            checked: root.themed
            onToggled: root.setThemed(!checked)
          }

          Row {
            spacing: Style.space(6)
            Repeater {
              model: [root.tbButton, root.tbActive, root.tbText]
              Rectangle {
                required property color modelData
                width: Style.space(14)
                height: width
                color: modelData
                border.width: 1
                border.color: Qt.rgba(root.fg.r, root.fg.g, root.fg.b, 0.4)
              }
            }
            PlainLabel {
              text: root.themed ? strings.t("colors.theme") : strings.t("colors.config")
              opacity: 0.6
              font.pixelSize: Style.font.bodySmall
            }
          }

          PanelSeparator { foreground: root.fg }

          Row {
            width: parent.width
            spacing: Style.space(6)

            Button {
              width: parent.width - restartButton.width - parent.spacing
              text: strings.t("action.editLayout")
              iconText: "\u{F03EB}"
              foreground: root.fg
              fontFamily: root.family
              bordered: true
              active: true
              onClicked: root.startEditing()
            }
            Button {
              id: restartButton
              text: strings.t("action.restart")
              iconText: "\u{F0709}"
              tooltipText: strings.t("action.restartTip")
              iconSpinning: restartProc.running
              foreground: root.fg
              fontFamily: root.family
              bordered: true
              onClicked: if (!restartProc.running) restartProc.running = true
            }
          }

          PlainLabel {
            width: parent.width
            wrapMode: Text.Wrap
            opacity: 0.6
            font.pixelSize: Style.font.caption
            text: strings.t("hint.rightClick")
          }

          PanelSeparator { foreground: root.fg }

          // About: what this is and where it lives.
          Item {
            width: parent.width
            implicitHeight: Math.max(aboutText.implicitHeight, githubButton.implicitHeight)

            Column {
              id: aboutText
              anchors.left: parent.left
              anchors.right: githubButton.left
              anchors.rightMargin: Style.space(8)
              anchors.verticalCenter: parent.verticalCenter
              spacing: Style.space(2)

              PlainLabel {
                width: parent.width
                font.bold: true
                font.pixelSize: Style.font.bodySmall
                text: root.version !== "" ? strings.t("about.name").arg(root.version) : "Better Touchbar"
              }
              PlainLabel {
                width: parent.width
                opacity: 0.6
                elide: Text.ElideNone
                wrapMode: Text.Wrap
                font.pixelSize: Style.font.caption
                text: strings.t("about.text")
              }
            }

            Button {
              id: githubButton
              anchors.right: parent.right
              anchors.verticalCenter: parent.verticalCenter
              text: "GitHub"
              iconText: "\u{F02A4}"
              tooltipText: root.projectUrl
              foreground: root.fg
              fontFamily: root.family
              fontSize: Style.font.bodySmall
              bordered: true
              onClicked: {
                Qt.openUrlExternally(root.projectUrl)
                root.close()
              }
            }
          }
        }

        // ================= Layout editor =================
        Column {
          visible: root.editing && root.draft !== null
          width: parent.width
          spacing: Style.space(12)

          Item {
            width: parent.width
            implicitHeight: layerGroup.implicitHeight

            ButtonGroup {
              id: layerGroup
              anchors.left: parent.left
              options: [{ value: "MediaLayerKeys", label: strings.t("layer.media") }, { value: "PrimaryLayerKeys", label: strings.t("layer.primary") }]
              value: root.editLayer
              foreground: root.fg
              fontFamily: root.family
              onChanged: function(v) { root.editLayer = v; root.selected = 0 }
            }
            PlainLabel {
              anchors.right: parent.right
              anchors.verticalCenter: parent.verticalCenter
              opacity: 0.6
              font.pixelSize: Style.font.bodySmall
              text: (root.editLayer === root.defaultLayerKey ? strings.t("editor.isDefault") : strings.t("editor.isFn"))
            }
          }

          TouchBarStrip {
            width: parent.width
            height: Style.space(46)
            buttons: root.draftButtons
            icons: root.icons
            outlines: root.ready && root.config.ShowButtonOutlines !== false
            buttonColor: root.tbButton
            textColor: root.tbText
            fontFamily: root.family
            interactive: true
            selectedIndex: Math.min(root.selected, root.draftButtons.length - 1)
            onPicked: function(i) { root.selected = i; root.focusKeys() }
          }

          Row {
            width: parent.width
            spacing: Style.space(16)

            // Palette
            Column {
              id: palette
              width: Style.space(200)
              spacing: Style.space(4)

              PanelSectionHeader {
                text: strings.t("editor.add")
                foreground: root.fg
                fontFamily: root.family
              }
              Repeater {
                model: Model.KINDS
                Button {
                  required property string modelData
                  width: palette.width
                  leftAlign: true
                  text: root.kindLabel(modelData)
                  iconText: Model.KIND_ICON[modelData]
                  foreground: root.fg
                  fontFamily: root.family
                  fontSize: Style.font.bodySmall
                  onClicked: root.addButton(modelData)
                }
              }
              Repeater {
                model: Model.PRESETS
                Button {
                  required property string modelData
                  width: palette.width
                  leftAlign: true
                  text: strings.t("preset." + modelData)
                  iconText: Model.PRESET_ICON[modelData]
                  foreground: root.fg
                  fontFamily: root.family
                  fontSize: Style.font.bodySmall
                  onClicked: root.addPreset(modelData)
                }
              }
            }

            // Inspector
            Column {
              id: inspector
              width: parent.width - palette.width - parent.spacing
              spacing: Style.space(8)

              PanelSectionHeader {
                text: strings.t("editor.selected")
                foreground: root.fg
                fontFamily: root.family
              }

              SettingRow {
                label: strings.t("field.kind")
                Dropdown {
                  anchors.right: parent.right
                  anchors.verticalCenter: parent.verticalCenter
                  width: Style.space(220)
                  showLabel: false
                  options: Model.KINDS.map(function(k) { return { value: k, label: root.kindLabel(k) } })
                  value: root.currentKind
                  foreground: root.fg
                  fontFamily: root.family
                  onChanged: function(v) { if (v !== root.currentKind) root.editCurrent(function(b) { return Model.withKind(b, v) }) }
                }
              }

              SettingRow {
                visible: root.currentKind === "text"
                label: strings.t("field.label")
                FieldInput {
                  text: root.current && root.current.Text !== undefined ? String(root.current.Text) : ""
                  // A glyph of the button's own font is another one, or none, in the bar's.
                  font.family: Model.fontFamily(root.current) || root.family
                  onCommitted: function(v) { root.setField("Text", v === "" ? " " : v) }
                }
              }

              SettingRow {
                visible: root.currentKind === "icon"
                label: strings.t("field.icon")
                Dropdown {
                  anchors.right: parent.right
                  anchors.verticalCenter: parent.verticalCenter
                  width: Style.space(220)
                  showLabel: false
                  options: Object.keys(root.icons)
                  value: Model.iconOf(root.current)
                  foreground: root.fg
                  fontFamily: root.family
                  onChanged: function(v) { root.editCurrent(function(b) { delete b.Svg; delete b.Theme; b.Icon = v; return b }) }
                }
              }

              SettingRow {
                visible: root.currentKind === "slider"
                label: strings.t("field.source")
                ButtonGroup {
                  anchors.right: parent.right
                  anchors.verticalCenter: parent.verticalCenter
                  options: [{ value: "volume", label: strings.t("source.volume") }, { value: "brightness", label: strings.t("source.brightness") }]
                  value: root.current && root.current.Slider ? root.current.Slider : ""
                  foreground: root.fg
                  fontFamily: root.family
                  onChanged: function(v) { root.setField("Slider", v) }
                }
              }

              SettingRow {
                visible: root.currentKind === "graph"
                label: strings.t("field.source")
                ButtonGroup {
                  anchors.right: parent.right
                  anchors.verticalCenter: parent.verticalCenter
                  options: [{ value: "cpu", label: "CPU" }, { value: "memory", label: strings.t("source.memory") }]
                  value: root.current && root.current.Graph ? root.current.Graph : ""
                  foreground: root.fg
                  fontFamily: root.family
                  onChanged: function(v) { root.setField("Graph", v) }
                }
              }

              SettingRow {
                visible: root.currentKind === "battery"
                label: strings.t("field.show")
                ButtonGroup {
                  anchors.right: parent.right
                  anchors.verticalCenter: parent.verticalCenter
                  options: [{ value: "percentage", label: strings.t("battery.percentage") }, { value: "icon", label: strings.t("battery.icon") }, { value: "both", label: strings.t("battery.both") }]
                  value: root.current && root.current.Battery ? root.current.Battery : ""
                  foreground: root.fg
                  fontFamily: root.family
                  onChanged: function(v) { root.setField("Battery", v) }
                }
              }

              SettingRow {
                visible: root.currentKind === "time"
                label: strings.t("field.format")
                FieldInput {
                  text: root.current && root.current.Time !== undefined ? String(root.current.Time) : ""
                  placeholderText: "24hr · 12hr · %H:%M"
                  onCommitted: function(v) { root.setField("Time", v === "" ? "24hr" : v) }
                }
              }

              SettingRow {
                visible: root.currentKind === "text" || root.currentKind === "icon"
                label: strings.t("field.action")
                FieldInput {
                  text: Model.actionText(root.current)
                  placeholderText: "PlayPause · LeftCtrl + F1"
                  onCommitted: function(v) { root.setField("Action", Model.parseAction(v)) }
                }
              }

              SettingRow {
                visible: root.currentKind === "text" || root.currentKind === "icon"
                label: strings.t("field.holdAction")
                FieldInput {
                  text: Model.actionText(root.current, "HoldAction")
                  placeholderText: strings.t("field.holdNone")
                  onCommitted: function(v) { root.setField("HoldAction", Model.parseAction(v)) }
                }
              }

              SettingRow {
                label: strings.t("field.width")
                Row {
                  anchors.right: parent.right
                  anchors.verticalCenter: parent.verticalCenter
                  spacing: Style.space(6)
                  Button { text: "−"; bordered: true; foreground: root.fg; fontFamily: root.family; onClicked: root.stepStretch(-1) }
                  PlainLabel {
                    anchors.verticalCenter: parent.verticalCenter
                    width: Style.space(24)
                    horizontalAlignment: Text.AlignHCenter
                    font.bold: true
                    text: Commons.I18n.formatNumber(Model.stretchOf(root.current))
                  }
                  Button { text: "+"; bordered: true; foreground: root.fg; fontFamily: root.family; onClicked: root.stepStretch(1) }
                }
              }

              SettingRow {
                visible: root.currentKind !== "spacer"
                label: root.currentKind === "graph" || root.currentKind === "slider" ? strings.t("field.lineColor") : strings.t("field.color")
                FieldInput {
                  text: root.current && root.current.Color !== undefined ? String(root.current.Color) : ""
                  placeholderText: strings.t("field.colorDefault")
                  onCommitted: function(v) {
                    if (v === "" || Model.validColor(v)) root.setField("Color", v)
                    else text = root.current && root.current.Color !== undefined ? String(root.current.Color) : ""
                  }
                }
              }

              Item {
                width: parent.width
                implicitHeight: moveRow.implicitHeight

                PlainLabel {
                  anchors.left: parent.left
                  anchors.right: moveRow.left
                  anchors.verticalCenter: parent.verticalCenter
                  wrapMode: Text.Wrap
                  opacity: 0.6
                  font.pixelSize: Style.font.bodySmall
                  text: strings.t("help." + root.currentKind)
                }
                Row {
                  id: moveRow
                  anchors.right: parent.right
                  spacing: Style.space(6)
                  Button { iconText: "\u{F004D}"; tooltipText: strings.t("editor.left"); bordered: true; foreground: root.fg; onClicked: root.moveCurrent(-1) }
                  Button { iconText: "\u{F0054}"; tooltipText: strings.t("editor.right"); bordered: true; foreground: root.fg; onClicked: root.moveCurrent(1) }
                  Button {
                    text: strings.t("editor.remove")
                    iconText: "\u{F09E7}"
                    bordered: true
                    foreground: root.fg
                    fontFamily: root.family
                    opacity: root.draftButtons.length > 1 ? 1 : 0.4
                    onClicked: root.removeCurrent()
                  }
                }
              }
            }
          }

          PanelSeparator { foreground: root.fg }

          SettingRow {
            label: strings.t("setting.doublePress")
            Row {
              anchors.right: parent.right
              anchors.verticalCenter: parent.verticalCenter
              spacing: Style.space(6)
              ButtonGroup {
                options: [{ value: "0", label: strings.t("doublePress.off") }, { value: "200", label: "200 ms" }, { value: "300", label: "300 ms" }, { value: "400", label: "400 ms" }]
                value: root.draft ? String(root.draft.DoublePressSwitchLayers) : "0"
                foreground: root.fg
                fontFamily: root.family
                onChanged: function(v) {
                  var next = Model.clone(root.draft)
                  next.DoublePressSwitchLayers = Number(v)
                  root.draft = next
                }
              }
            }
          }

          PlainLabel {
            width: parent.width
            wrapMode: Text.Wrap
            opacity: 0.6
            font.pixelSize: Style.font.caption
            text: strings.t("editor.keys")
          }
        }
      }
    }
  }

  // ---- Small pieces ----

  component PlainLabel: Text {
    textFormat: Text.PlainText
    color: root.fg
    font.family: root.family
    font.pixelSize: Style.font.body
    elide: Text.ElideRight
  }

  // A label on the left and whatever control is put in it on the right.
  component SettingRow: Item {
    property string label: ""
    // The share of the row the label may take; the control has the rest.
    property real labelShare: 0.4
    width: parent ? parent.width : 0
    implicitHeight: Math.max(Style.spacing.controlHeight, rowLabel.implicitHeight)
    Text {
      id: rowLabel
      anchors.left: parent.left
      anchors.verticalCenter: parent.verticalCenter
      width: parent.width * parent.labelShare
      textFormat: Text.PlainText
      elide: Text.ElideRight
      text: parent.label
      color: root.fg
      font.family: root.family
      font.pixelSize: Style.font.body
    }
  }

  component ToggleRow: Item {
    id: toggleRow
    property string label: ""
    property bool checked: false
    signal toggled()
    width: parent ? parent.width : 0
    implicitHeight: Math.max(toggleLabel.implicitHeight, toggle.implicitHeight)
    Text {
      id: toggleLabel
      anchors.left: parent.left
      anchors.right: toggle.left
      anchors.verticalCenter: parent.verticalCenter
      textFormat: Text.PlainText
      elide: Text.ElideRight
      text: toggleRow.label
      color: root.fg
      font.family: root.family
      font.pixelSize: Style.font.body
    }
    ToggleSwitch {
      id: toggle
      anchors.right: parent.right
      anchors.verticalCenter: parent.verticalCenter
      checked: toggleRow.checked
      busy: setProc.running
      trackHeight: Math.round(toggleLabel.font.pixelSize * 1.2)
      cursorPad: Style.space(3)
      foreground: root.fg
      onToggled: toggleRow.toggled()
    }
  }

  // A text field that hands its text over on Enter or when it loses focus,
  // and lets the panel's keys go while it is being typed in.
  component FieldInput: TextField {
    id: field
    signal committed(string value)
    anchors.right: parent ? parent.right : undefined
    anchors.verticalCenter: parent ? parent.verticalCenter : undefined
    width: Style.space(220)
    foreground: root.fg
    font.family: root.family
    font.pixelSize: Style.font.body
    onActiveFocusChanged: {
      root.editingText = activeFocus
      if (!activeFocus) committed(text.trim())
    }
    onAccepted: root.focusKeys()
    Keys.onEscapePressed: root.focusKeys()
  }
}
