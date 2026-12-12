import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

// Printers: edit, reorder and remove them, and add ones found on the network.
// Every change applies (and is saved) at once.
Kirigami.ScrollablePage {
    id: page

    property var appState
    property var backend
    // A printer key to open the editor for, or "+" to open it for a new printer.
    property string editKey: ""

    readonly property var printers: appState ? appState.printers : []
    readonly property var newOnNetwork: {
        const known = printers.map(p => p.host);
        return (appState ? appState.discovered : []).filter(f => !known.includes(f.host.replace(/:\d+$/, ""))
                                                                  && !printers.some(p => p.config.host === f.host));
    }

    title: "Printers"

    function configs() {
        return printers.map(p => p.config);
    }
    function apply(list) {
        backend.command(JSON.stringify({ type: "setPrinters", printers: list }));
    }
    function move(index, delta) {
        const list = configs();
        const [item] = list.splice(index, 1);
        list.splice(index + delta, 0, item);
        apply(list);
    }
    function remove(index) {
        const list = configs();
        list.splice(index, 1);
        apply(list);
    }

    actions: [
        Kirigami.Action {
            text: "Add Printer…"
            icon.name: "list-add"
            onTriggered: editor.openNew()
        }
    ]

    Component.onCompleted: {
        backend.command(JSON.stringify({ type: "discover", on: true }));
        if (editKey === "+") {
            Qt.callLater(editor.openNew);
        } else if (editKey !== "") {
            const index = printers.findIndex(p => p.key === editKey);
            if (index >= 0) {
                Qt.callLater(() => editor.openFor(index));
            }
        }
    }
    Component.onDestruction: backend.command(JSON.stringify({ type: "discover", on: false }))

    ColumnLayout {
        spacing: Kirigami.Units.largeSpacing

        Kirigami.InlineMessage {
            Layout.fillWidth: true
            visible: page.appState && !page.appState.persist
            type: Kirigami.MessageType.Information
            text: "PrintWrangler was started with printers on the command line, so changes here last until it quits."
        }
        Kirigami.InlineMessage {
            Layout.fillWidth: true
            visible: page.appState && page.appState.saveError !== ""
            type: Kirigami.MessageType.Error
            text: page.appState ? page.appState.saveError : ""
        }

        Kirigami.ListSectionHeader {
            Layout.fillWidth: true
            text: "Your printers"
        }

        QQC2.Label {
            Layout.fillWidth: true
            visible: page.printers.length === 0
            text: "No printers yet. Add one, or pick one found on your network below."
            wrapMode: Text.Wrap
            color: Kirigami.Theme.disabledTextColor
        }

        Repeater {
            model: page.printers.length

            delegate: QQC2.ItemDelegate {
                id: row

                required property int index
                readonly property var printer: page.printers[index]

                Layout.fillWidth: true
                onClicked: editor.openFor(index)

                contentItem: RowLayout {
                    spacing: Kirigami.Units.largeSpacing

                    Rectangle {
                        implicitWidth: Kirigami.Units.smallSpacing * 2
                        implicitHeight: implicitWidth
                        radius: width / 2
                        color: row.printer.connection === "online" ? Kirigami.Theme.positiveTextColor
                             : row.printer.connection === "offline" ? Kirigami.Theme.negativeTextColor
                             : Kirigami.Theme.neutralTextColor
                    }
                    ColumnLayout {
                        Layout.fillWidth: true
                        spacing: 0

                        QQC2.Label {
                            Layout.fillWidth: true
                            text: row.printer.name
                            font.bold: true
                            elide: Text.ElideRight
                        }
                        QQC2.Label {
                            Layout.fillWidth: true
                            text: {
                                const p = row.printer;
                                const where = p.config.host;
                                if (p.connection === "offline") {
                                    return where + " · can't connect: " + p.error;
                                }
                                if (p.connection === "connecting") {
                                    return where + " · connecting…";
                                }
                                const cams = p.cameras.length;
                                return where + " · " + (p.status ? p.status.state : "online")
                                       + " · " + (cams === 1 ? "1 camera" : `${cams} cameras`);
                            }
                            elide: Text.ElideRight
                            font: Kirigami.Theme.smallFont
                            opacity: 0.8
                        }
                    }
                    QQC2.ToolButton {
                        icon.name: "go-up"
                        text: "Move Up"
                        display: QQC2.AbstractButton.IconOnly
                        enabled: row.index > 0
                        onClicked: page.move(row.index, -1)
                        QQC2.ToolTip.text: text
                        QQC2.ToolTip.visible: hovered
                    }
                    QQC2.ToolButton {
                        icon.name: "go-down"
                        text: "Move Down"
                        display: QQC2.AbstractButton.IconOnly
                        enabled: row.index < page.printers.length - 1
                        onClicked: page.move(row.index, 1)
                        QQC2.ToolTip.text: text
                        QQC2.ToolTip.visible: hovered
                    }
                    QQC2.ToolButton {
                        icon.name: "document-edit"
                        text: "Edit"
                        display: QQC2.AbstractButton.IconOnly
                        onClicked: editor.openFor(row.index)
                        QQC2.ToolTip.text: text
                        QQC2.ToolTip.visible: hovered
                    }
                    QQC2.ToolButton {
                        icon.name: "edit-delete-remove"
                        text: "Remove"
                        display: QQC2.AbstractButton.IconOnly
                        onClicked: page.remove(row.index)
                        QQC2.ToolTip.text: text
                        QQC2.ToolTip.visible: hovered
                    }
                }
            }
        }

        Kirigami.ListSectionHeader {
            Layout.fillWidth: true
            text: "On your network"
        }

        RowLayout {
            Layout.fillWidth: true
            visible: page.newOnNetwork.length === 0
            spacing: Kirigami.Units.largeSpacing

            QQC2.BusyIndicator {
                running: visible
                implicitWidth: Kirigami.Units.iconSizes.medium
                implicitHeight: implicitWidth
            }
            QQC2.Label {
                Layout.fillWidth: true
                text: (page.appState && page.appState.discovered.length > 0)
                      ? "Looking for more printers… Everything found so far is already added."
                      : "Looking for printers that announce themselves (Moonraker with zeroconf, Snapmaker)…"
                wrapMode: Text.Wrap
                color: Kirigami.Theme.disabledTextColor
            }
        }

        Repeater {
            model: page.newOnNetwork.length

            delegate: QQC2.ItemDelegate {
                id: found

                required property int index
                readonly property var info: page.newOnNetwork[index]

                Layout.fillWidth: true
                onClicked: page.apply(page.configs().concat([{ host: info.host, name: info.name }]))

                contentItem: RowLayout {
                    spacing: Kirigami.Units.largeSpacing

                    Kirigami.Icon {
                        source: "network-server"
                        implicitWidth: Kirigami.Units.iconSizes.smallMedium
                        implicitHeight: implicitWidth
                    }
                    ColumnLayout {
                        Layout.fillWidth: true
                        spacing: 0

                        QQC2.Label {
                            Layout.fillWidth: true
                            text: found.info.name
                            font.bold: true
                            elide: Text.ElideRight
                        }
                        QQC2.Label {
                            Layout.fillWidth: true
                            text: found.info.host + (found.info.kind === "snapmaker" ? " · Snapmaker" : " · Moonraker")
                            font: Kirigami.Theme.smallFont
                            opacity: 0.8
                        }
                    }
                    QQC2.Button {
                        text: "Add"
                        icon.name: "list-add"
                        onClicked: found.clicked()
                    }
                }
            }
        }

        QQC2.Label {
            Layout.fillWidth: true
            Layout.topMargin: Kirigami.Units.largeSpacing
            text: "Saved in " + (page.appState ? page.appState.configPath : "")
            visible: page.appState && page.appState.persist
            font: Kirigami.Theme.smallFont
            color: Kirigami.Theme.disabledTextColor
            wrapMode: Text.Wrap
        }
    }

    PrinterDialog {
        id: editor

        printers: page.printers
        onSaveRequested: (index, config) => {
            const list = page.configs();
            if (index < 0) {
                list.push(config);
            } else {
                list[index] = config;
            }
            page.apply(list);
        }
    }
}
