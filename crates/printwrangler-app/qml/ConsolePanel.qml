import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

// One printer's G-code console: Moonraker's recent history, then live output,
// errors in red. Read-only unless console commands are on in Settings; print
// controls show when those are on.
ColumnLayout {
    id: panel

    property var printer
    property var backend
    property bool canSend: false
    property bool canControl: false

    signal controlRequested(string action)
    signal closeRequested

    spacing: 0

    readonly property string key: printer ? printer.key : ""
    readonly property string printState: printer && printer.status ? printer.status.state : ""

    // What has been read so far: Moonraker's history generation and the last line.
    property real generation: -1
    property real seq: 0
    property bool follow: true

    function refresh() {
        if (key === "") {
            lines.clear();
            return;
        }
        const r = JSON.parse(backend.consoleSince(key, Math.max(0, generation), seq));
        if (r.reset) {
            lines.clear();
            seq = 0;
        }
        for (const l of r.lines) {
            lines.append({ line: l.text, kind: l.kind, time: l.time });
            seq = l.seq;
        }
        generation = r.generation;
        if (follow) {
            Qt.callLater(() => list.positionViewAtEnd());
        }
    }
    onKeyChanged: {
        generation = -1;
        seq = 0;
        follow = true;
        refresh();
    }
    // Changes whenever the printer's console gets lines.
    readonly property string stamp: printer && printer.console
                                    ? `${printer.console.generation}:${printer.console.seq}` : ""
    onStampChanged: refresh()

    ListModel {
        id: lines
    }

    // Header
    RowLayout {
        Layout.fillWidth: true
        Layout.margins: Kirigami.Units.largeSpacing
        spacing: Kirigami.Units.smallSpacing

        Kirigami.Icon {
            source: "utilities-terminal"
            implicitWidth: Kirigami.Units.iconSizes.smallMedium
            implicitHeight: implicitWidth
        }
        Kirigami.Heading {
            Layout.fillWidth: true
            level: 3
            text: panel.printer ? panel.printer.name : ""
            elide: Text.ElideRight
        }
        QQC2.Label {
            text: panel.printState
            opacity: 0.7
        }
        QQC2.ToolButton {
            icon.name: "window-close"
            text: "Close"
            display: QQC2.AbstractButton.IconOnly
            onClicked: panel.closeRequested()
            QQC2.ToolTip.text: text
            QQC2.ToolTip.visible: hovered
        }
    }

    // Print controls
    Flow {
        Layout.fillWidth: true
        Layout.leftMargin: Kirigami.Units.largeSpacing
        Layout.rightMargin: Kirigami.Units.largeSpacing
        Layout.bottomMargin: Kirigami.Units.smallSpacing
        visible: panel.canControl
        spacing: Kirigami.Units.smallSpacing

        readonly property bool online: panel.printer && panel.printer.connection === "online"

        QQC2.Button {
            text: panel.printState === "paused" ? "Resume" : "Pause"
            icon.name: panel.printState === "paused" ? "media-playback-start" : "media-playback-pause"
            enabled: parent.online && (panel.printState === "printing" || panel.printState === "paused")
            onClicked: panel.controlRequested(panel.printState === "paused" ? "resume" : "pause")
        }
        QQC2.Button {
            text: "Cancel Print…"
            icon.name: "process-stop"
            enabled: parent.online && (panel.printState === "printing" || panel.printState === "paused")
            onClicked: panel.controlRequested("cancel")
        }
        QQC2.Button {
            text: "Emergency Stop…"
            icon.name: "dialog-warning"
            enabled: parent.online
            onClicked: panel.controlRequested("estop")
        }
    }

    Kirigami.Separator {
        Layout.fillWidth: true
    }

    // Output
    Item {
        Layout.fillWidth: true
        Layout.fillHeight: true

        ListView {
            id: list

            anchors.fill: parent
            anchors.margins: Kirigami.Units.smallSpacing
            clip: true
            model: lines
            boundsBehavior: Flickable.StopAtBounds
            QQC2.ScrollBar.vertical: QQC2.ScrollBar {}
            onMovementEnded: panel.follow = atYEnd
            onContentHeightChanged: if (panel.follow) positionViewAtEnd()

            delegate: TextEdit {
                required property string line
                required property string kind
                required property real time

                width: ListView.view.width - Kirigami.Units.largeSpacing
                readOnly: true
                selectByMouse: true
                wrapMode: TextEdit.Wrap
                font: Kirigami.Theme.fixedWidthFont
                textFormat: TextEdit.PlainText
                color: kind === "error" ? Kirigami.Theme.negativeTextColor
                     : kind === "command" ? Kirigami.Theme.linkColor
                     : Kirigami.Theme.textColor
                selectionColor: Kirigami.Theme.highlightColor
                selectedTextColor: Kirigami.Theme.highlightedTextColor
                text: Qt.formatTime(new Date(time * 1000), "hh:mm:ss") + "  "
                      + (kind === "command" ? "> " : "") + line
            }
        }

        Kirigami.PlaceholderMessage {
            anchors.centerIn: parent
            width: parent.width - Kirigami.Units.gridUnit * 2
            visible: lines.count === 0
            text: panel.printer && panel.printer.connection !== "online" ? "Not connected" : "Nothing yet"
        }

        QQC2.Button {
            anchors.right: parent.right
            anchors.bottom: parent.bottom
            anchors.margins: Kirigami.Units.largeSpacing
            visible: !panel.follow
            text: "Latest"
            icon.name: "go-bottom"
            onClicked: {
                panel.follow = true;
                list.positionViewAtEnd();
            }
        }
    }

    Kirigami.Separator {
        Layout.fillWidth: true
    }

    // Command line
    RowLayout {
        Layout.fillWidth: true
        Layout.margins: Kirigami.Units.smallSpacing
        visible: panel.canSend
        spacing: Kirigami.Units.smallSpacing

        // Sent commands, newest last, and where Up/Down is in them.
        property var history: []
        property int historyIndex: -1

        QQC2.TextField {
            id: input

            Layout.fillWidth: true
            font: Kirigami.Theme.fixedWidthFont
            placeholderText: "G-code, e.g. M115"
            enabled: panel.printer && panel.printer.connection === "online"
            onAccepted: send.clicked()
            Keys.onUpPressed: {
                const h = parent.history;
                if (h.length === 0) {
                    return;
                }
                parent.historyIndex = parent.historyIndex < 0 ? h.length - 1 : Math.max(0, parent.historyIndex - 1);
                text = h[parent.historyIndex];
            }
            Keys.onDownPressed: {
                const h = parent.history;
                if (parent.historyIndex < 0) {
                    return;
                }
                parent.historyIndex++;
                if (parent.historyIndex >= h.length) {
                    parent.historyIndex = -1;
                    text = "";
                } else {
                    text = h[parent.historyIndex];
                }
            }
        }
        QQC2.Button {
            id: send
            text: "Send"
            icon.name: "document-send"
            enabled: input.enabled && input.text.trim() !== ""
            onClicked: {
                const script = input.text.trim();
                if (script === "") {
                    return;
                }
                panel.backend.command(JSON.stringify({ type: "gcode", key: panel.key, script: script }));
                const h = parent.history.filter(s => s !== script);
                h.push(script);
                parent.history = h.slice(-50);
                parent.historyIndex = -1;
                input.text = "";
                panel.follow = true;
            }
        }
    }
    QQC2.Label {
        Layout.fillWidth: true
        Layout.margins: Kirigami.Units.largeSpacing
        visible: !panel.canSend
        text: "Read-only. Sending G-code can be turned on in Settings."
        wrapMode: Text.Wrap
        font: Kirigami.Theme.smallFont
        color: Kirigami.Theme.disabledTextColor
    }

    function focusInput() {
        if (canSend) {
            input.forceActiveFocus();
        }
    }
}
