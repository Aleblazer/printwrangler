import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Window
import org.kde.kirigami as Kirigami
import org.printwall.app

Kirigami.ApplicationWindow {
    id: root

    width: 1280
    height: 760
    minimumWidth: 200
    minimumHeight: 120
    title: "PrintWall"

    Backend {
        id: appBackend
    }

    readonly property var appState: appBackend.stateJson ? JSON.parse(appBackend.stateJson)
                                                      : ({ printers: [], configPath: "" })
    readonly property var printers: appState.printers

    function toggleFullScreen() {
        if (root.visibility === Window.FullScreen) {
            root.showNormal();
        } else {
            root.showFullScreen();
        }
    }

    Shortcut {
        sequences: [StandardKey.FullScreen, "F11"]
        onActivated: root.toggleFullScreen()
    }

    pageStack.initialPage: Kirigami.Page {
        padding: 0
        globalToolBarStyle: Kirigami.ApplicationHeaderStyle.None

        Item {
            id: wall

            anchors.fill: parent
            anchors.margins: spacing

            readonly property real spacing: Kirigami.Units.smallSpacing
            readonly property int count: root.printers.length
            // Average aspect of each printer's main camera, so a wall of 4:3
            // cameras packs differently from a wall of 16:9 ones.
            readonly property real aspect: {
                let sum = 0, n = 0;
                for (const p of root.printers) {
                    if (p.cameras.length > 0) {
                        sum += p.cameras[0].aspect;
                        n++;
                    }
                }
                return n > 0 ? sum / n : 16 / 9;
            }
            readonly property int columns: Math.max(1, appBackend.gridColumns(count, width, height, aspect, spacing))
            readonly property int rows: Math.max(1, Math.ceil(count / columns))
            readonly property real cellWidth: (width - spacing * (columns - 1)) / columns
            readonly property real cellHeight: (height - spacing * (rows - 1)) / rows

            Grid {
                columns: wall.columns
                spacing: wall.spacing

                Repeater {
                    // By count, so tiles survive each state update.
                    model: wall.count

                    PrinterTile {
                        required property int index
                        width: wall.cellWidth
                        height: wall.cellHeight
                        printer: root.printers[index]
                        backend: appBackend
                    }
                }
            }

            Kirigami.PlaceholderMessage {
                anchors.centerIn: parent
                width: parent.width - Kirigami.Units.gridUnit * 4
                visible: wall.count === 0
                icon.name: "camera-web"
                text: "No printers yet"
                explanation: "Add printers to " + root.appState.configPath
                             + ", or start PrintWall with their addresses, for example: printwall voron.local"
            }
        }
    }
}
