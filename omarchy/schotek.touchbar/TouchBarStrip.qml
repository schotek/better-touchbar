import QtQuick
import qs.Commons
import "Model.js" as Model

// A drawing of the Touch Bar: one layer's buttons at their widths, in the
// colours the daemon would use. Graphs, sliders and the battery show a
// stand-in reading; it is a picture of the layout, not a live mirror.
Rectangle {
  id: root

  property var buttons: []
  property var icons: ({})
  property bool outlines: true
  property color buttonColor: "#333333"
  property color textColor: "#ffffff"
  property string fontFamily: Style.font.family
  // The daemon adds Esc on Macs without a physical key.
  property bool showEsc: true
  property bool interactive: false
  property int selectedIndex: -1

  signal picked(int index)

  readonly property int gap: Math.max(2, Math.round(height * 0.08))
  readonly property real units: {
    var total = showEsc ? 1 : 0
    for (var i = 0; i < buttons.length; i++) total += Model.stretchOf(buttons[i])
    return Math.max(1, total)
  }
  readonly property int count: buttons.length + (showEsc ? 1 : 0)
  // Every unit is a slot with a gap after it, so a wide button spans its gaps too.
  readonly property real unitWidth: (width - padding * 2 - gap * (units - 1)) / units
  readonly property int padding: gap
  readonly property real labelSize: Math.max(8, Math.round(height * 0.3))

  color: "#000000"
  radius: Math.round(height * 0.16)

  Row {
    x: root.padding
    y: root.padding
    height: root.height - root.padding * 2
    spacing: root.gap

    Rectangle {
      visible: root.showEsc
      width: root.unitWidth
      height: parent.height
      radius: root.radius * 0.8
      color: root.outlines ? root.buttonColor : "transparent"
      opacity: 0.55

      Text {
        anchors.centerIn: parent
        textFormat: Text.PlainText
        text: "esc"
        color: root.textColor
        font.family: root.fontFamily
        font.pixelSize: root.labelSize
        font.bold: true
      }
    }

    Repeater {
      model: root.buttons

      Rectangle {
        id: cell
        required property var modelData
        required property int index

        readonly property string kind: Model.kindOf(modelData)
        readonly property bool selected: root.selectedIndex === index
        readonly property color ownColor: modelData.Color !== undefined && Model.validColor(modelData.Color) ? modelData.Color : "transparent"
        readonly property bool colorIsBackground: kind !== "graph" && kind !== "slider" && ownColor.a > 0

        width: Math.max(1, root.unitWidth * Model.stretchOf(modelData) + root.gap * (Model.stretchOf(modelData) - 1))
        height: parent.height
        radius: root.radius * 0.8
        clip: true
        color: kind === "spacer" ? "transparent" : (colorIsBackground ? ownColor : (root.outlines ? root.buttonColor : "transparent"))
        border.width: selected ? Math.max(2, Math.round(root.height * 0.04)) : (kind === "spacer" && root.interactive ? 1 : 0)
        border.color: selected ? "#ffffff" : Qt.rgba(1, 1, 1, 0.25)

        // Slider: the level as a fill from the left.
        Rectangle {
          visible: cell.kind === "slider"
          width: parent.width * 0.5
          height: parent.height
          radius: parent.radius
          color: cell.ownColor.a > 0 ? cell.ownColor : Qt.rgba(root.textColor.r, root.textColor.g, root.textColor.b, 0.3)
        }

        // Graph: a flat history line along the bottom third.
        Canvas {
          visible: cell.kind === "graph"
          anchors.fill: parent
          property color stroke: cell.ownColor.a > 0 ? cell.ownColor : Qt.rgba(root.textColor.r, root.textColor.g, root.textColor.b, 0.6)
          onStrokeChanged: requestPaint()
          onWidthChanged: requestPaint()
          onPaint: {
            var ctx = getContext("2d")
            ctx.reset()
            if (width <= 0) return
            var pts = [0.7, 0.62, 0.75, 0.5, 0.66, 0.4, 0.6, 0.7, 0.55, 0.62]
            ctx.strokeStyle = stroke
            ctx.lineWidth = 1.5
            ctx.beginPath()
            for (var i = 0; i < pts.length; i++) {
              var x = width * i / (pts.length - 1)
              var y = height * (0.45 + pts[i] * 0.5)
              if (i === 0) ctx.moveTo(x, y); else ctx.lineTo(x, y)
            }
            ctx.stroke()
          }
        }

        Image {
          visible: cell.kind === "icon" && status === Image.Ready
          anchors.centerIn: parent
          readonly property string path: root.icons[Model.iconOf(cell.modelData)] || ""
          source: path !== "" ? "file://" + path : ""
          sourceSize.height: Math.round(parent.height * 0.62)
          height: sourceSize.height
          fillMode: Image.PreserveAspectFit
          asynchronous: true
        }

        Text {
          anchors.centerIn: parent
          width: parent.width - 4
          horizontalAlignment: Text.AlignHCenter
          elide: Text.ElideRight
          textFormat: Text.PlainText
          color: root.textColor
          readonly property bool ownFont: cell.kind === "text" && cell.modelData.Font !== undefined
          font.family: ownFont ? String(cell.modelData.Font).split(":")[0] : root.fontFamily
          font.pixelSize: ownFont ? Math.round(root.labelSize * 1.25) : root.labelSize
          font.bold: !ownFont
          visible: text !== ""
          text: {
            var b = cell.modelData
            switch (cell.kind) {
            case "text": return String(b.Text)
            case "icon":
              // An icon the panel can't draw (a theme's) shows its name.
              return (root.icons[Model.iconOf(b)] && !b.Theme) ? "" : Model.iconOf(b)
            case "slider": return b.Slider === "brightness" ? "\u{F00DF}" : "\u{F057E}"
            case "graph": return b.Graph === "memory" ? "RAM" : "CPU"
            case "battery": return b.Battery === "icon" ? "\u{F0080}" : (b.Battery === "both" ? "\u{F0080} 82%" : "82%")
            case "time": return Qt.formatTime(new Date(), b.Time === "12hr" ? "h:mm AP" : "HH:mm")
            default: return ""
            }
          }
        }

        MouseArea {
          anchors.fill: parent
          enabled: root.interactive
          cursorShape: Qt.PointingHandCursor
          onClicked: root.picked(cell.index)
        }
      }
    }
  }
}
