import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import QtQuick.Window
import org.kde.kirigami as Kirigami
import org.printwrangler.app

// One printer: its main camera filling the tile, other cameras as thumbnails,
// and a status overlay that sheds detail as the tile gets smaller.
// With `pane` set, it is instead a pane for one camera broken out of the
// printer's tile, labelled with just the status dot and printer name.
Rectangle {
    id: tile

    property var printer
    property var backend
    // Remembers crop and camera choices per printer (see Main.qml).
    property var viewMemory
    // Window-wide actions offered at the end of the context menu.
    property list<QtObject> appActions
    // App options (appState.options): print controls show only when on.
    property var options: ({})
    // The webcam name this pane shows, for a broken-out camera; "" for the
    // printer's own tile.
    property string pane: ""
    readonly property bool isPane: pane !== ""

    signal editRequested
    signal consoleRequested
    // "pause", "resume", "cancel" or "estop"; Main asks before the last two.
    signal controlRequested(string action)

    // Click a thumbnail to make it the main camera; double-click to crop or fit;
    // scroll or pinch to zoom and drag to pan. All of it is remembered by
    // printer key, and zoom and pan by webcam name too.
    // Bindings on the remembered state, so they also pick it up once it loads.
    readonly property string key: printer ? printer.key : ""
    // A pane remembers its crop and zoom apart from the printer's tile.
    readonly property string memoryKey: isPane ? `${key}#${pane}` : key
    readonly property var saved: viewMemory && key !== "" ? viewMemory.get(memoryKey) : ({})
    // Webcam names broken out into panes of their own.
    readonly property var brokenOut: viewMemory && key !== "" ? viewMemory.get(key).panes || [] : []
    function setBrokenOut(name, out) {
        const list = brokenOut.filter(n => n !== name);
        if (out) {
            list.push(name);
        }
        viewMemory.set(key, "panes", list);
    }
    readonly property string selectedCamera: saved.camera || ""
    readonly property bool crop: saved.crop || false
    function selectCamera(name) {
        viewMemory.set(key, "camera", name);
    }
    function toggleCrop() {
        viewMemory.set(memoryKey, "crop", !crop);
    }
    // Zoom and pan per camera: {name: {zoom, x, y}}.
    readonly property var savedViews: saved.views || ({})
    function restoreView() {
        const v = mainCamera ? savedViews[mainCamera.name] : undefined;
        mainFeed.zoom = v ? v.zoom : 1;
        mainFeed.center = v ? Qt.point(v.x, v.y) : Qt.point(0.5, 0.5);
    }
    function saveView() {
        if (!mainCamera || !mainFeed.hasFrame) {
            return; // the view is only clamped once a frame's shape is known
        }
        const views = Object.assign({}, savedViews);
        if (mainFeed.zoom > 1) {
            views[mainCamera.name] = {
                zoom: Math.round(mainFeed.zoom * 1000) / 1000,
                x: Math.round(mainFeed.center.x * 10000) / 10000,
                y: Math.round(mainFeed.center.y * 10000) / 10000
            };
        } else if (views[mainCamera.name] !== undefined) {
            delete views[mainCamera.name];
        } else {
            return;
        }
        viewMemory.set(memoryKey, "views", views);
    }

    readonly property var status: printer ? printer.status : null
    // Every camera the printer shows, then the ones this tile shows.
    readonly property var allCameras: printer ? printer.cameras : []
    readonly property var cameras: isPane ? allCameras.filter(c => c.name === pane)
                                          : allCameras.filter(c => !brokenOut.includes(c.name))
    readonly property var mainCamera: {
        for (const c of cameras) {
            if (c.name === selectedCamera) {
                return c;
            }
        }
        return cameras.length > 0 ? cameras[0] : null;
    }
    readonly property var otherCameras: cameras.filter(c => !mainCamera || c.id !== mainCamera.id)

    readonly property string printState: {
        if (!printer || printer.connection === "connecting") {
            return "connecting";
        }
        if (printer.connection === "offline") {
            return "offline";
        }
        return status ? status.state : "connecting";
    }
    readonly property bool active: printState === "printing" || printState === "paused"
    readonly property bool online: printer !== undefined && printer !== null && printer.connection === "online"
    readonly property int consoleErrors: printer && printer.console ? printer.console.errors : 0
    readonly property var slots: status && status.slots ? status.slots : []
    readonly property var spool: printer ? printer.spool : null
    // One line about the filament in use: the Spoolman spool, else the active slot.
    readonly property string filamentText: {
        const grams = w => w === null || w === undefined ? "" : ` · ${Math.round(w)} g left`;
        if (spool) {
            return [spool.name, spool.material].filter(s => s).join(" · ") + grams(spool.remainingWeight);
        }
        const a = slots.find(s => s.active);
        return a ? [a.label, a.name || a.material].filter(s => s).join(" · ") : "";
    }
    // Size classes: full detail, one line, or just a name and a bar.
    readonly property bool compact: width < Kirigami.Units.gridUnit * 18 || height < Kirigami.Units.gridUnit * 10
    readonly property bool tiny: width < Kirigami.Units.gridUnit * 9 || height < Kirigami.Units.gridUnit * 5

    color: "black"
    radius: Kirigami.Units.cornerRadius
    clip: true

    Kirigami.Theme.colorSet: Kirigami.Theme.Complementary
    Kirigami.Theme.inherit: false

    function stateColor(state) {
        switch (state) {
        case "printing":
            return "#1bb3fa"; // brighter than the theme's highlight, to read over video
        case "paused":
        case "startup":
        case "connecting":
            return Kirigami.Theme.neutralTextColor;
        case "complete":
            return Kirigami.Theme.positiveTextColor;
        case "standby":
            return Kirigami.Theme.disabledTextColor;
        default: // error, shutdown, cancelled, offline, disconnected
            return Kirigami.Theme.negativeTextColor;
        }
    }

    function duration(seconds) {
        const s = Math.max(0, Math.round(seconds));
        const h = Math.floor(s / 3600), m = Math.floor(s % 3600 / 60);
        return h > 0 ? `${h}h ${m}m` : m > 0 ? `${m}m` : `${s}s`;
    }

    function heater(label, h) {
        if (!h) {
            return "";
        }
        const t = Math.round(h.temperature);
        return h.target > 0 ? `${label} ${t}°/${Math.round(h.target)}°` : `${label} ${t}°`;
    }

    function toolLabel(tool) {
        const n = tool.replace(/^extruder/, "");
        return n === "" ? "Nozzle" : "T" + n;
    }

    // A CameraView that tells the backend what size it is shown at, so the
    // stream is scaled down before it reaches the GPU.
    component CameraFeed: CameraView {
        id: feed

        property var info

        camera: info ? info.id : ""
        flipHorizontal: info ? info.flipH : false
        flipVertical: info ? info.flipV : false
        cameraRotation: info ? info.rotation : 0

        // Reports the whole picture's size as drawn, so a cropped or zoomed
        // view asks for more pixels (never more than the camera sends).
        function report() {
            if (camera !== "") {
                const w = sourceWidth > 0 ? sourceWidth : width;
                const h = frameSize.width > 0 ? w * frameSize.height / frameSize.width : height;
                tile.backend.command(JSON.stringify({
                    type: "viewport",
                    camera: camera,
                    width: Math.round(w * Screen.devicePixelRatio),
                    height: Math.round(h * Screen.devicePixelRatio)
                }));
            }
        }
        onSourceWidthChanged: reportTimer.restart()
        onWidthChanged: reportTimer.restart()
        onHeightChanged: reportTimer.restart()
        onCameraChanged: reportTimer.restart()

        Timer {
            id: reportTimer
            interval: 250
            onTriggered: feed.report()
        }
    }

    CameraFeed {
        id: mainFeed
        anchors.fill: parent
        info: tile.mainCamera
        fill: tile.crop
        interactive: true // the wheel zooms; see CameraView

        readonly property bool zoomed: zoom > 1.001

        onCameraChanged: tile.restoreView()
        Component.onCompleted: tile.restoreView()
        onViewChanged: saveViewTimer.restart()

        Timer {
            id: saveViewTimer
            interval: 600
            onTriggered: tile.saveView()
        }
    }

    // Mouse, touchpad and touch: scroll (in CameraView) or pinch zooms around the pointer,
    // drag pans, double-click resets the zoom (or toggles crop when not zoomed),
    // right-click or long-press opens the menu.
    Item {
        anchors.fill: parent

        TapHandler {
            acceptedButtons: Qt.RightButton
            onTapped: menu.popup()
        }
        TapHandler {
            acceptedButtons: Qt.LeftButton
            onDoubleTapped: mainFeed.zoomed ? mainFeed.resetView() : tile.toggleCrop()
            onLongPressed: menu.popup()
        }
        DragHandler {
            id: drag
            target: null
            enabled: mainFeed.canPan
            acceptedButtons: Qt.LeftButton | Qt.MiddleButton
            cursorShape: Qt.ClosedHandCursor
            onTranslationChanged: delta => mainFeed.panBy(Qt.point(delta.x, delta.y))
        }
        PinchHandler {
            target: null
            onScaleChanged: delta => mainFeed.zoomAt(delta, centroid.position)
            onTranslationChanged: delta => mainFeed.panBy(Qt.point(delta.x, delta.y))
        }
        HoverHandler {
            cursorShape: mainFeed.canPan ? Qt.OpenHandCursor : Qt.ArrowCursor
        }
    }

    QQC2.Menu {
        id: menu

        QQC2.MenuItem {
            text: "Crop to Fill"
            checkable: true
            checked: tile.crop
            enabled: tile.mainCamera !== null
            onTriggered: tile.toggleCrop()
        }
        QQC2.MenuItem {
            text: "Reset Zoom"
            icon.name: "zoom-original"
            enabled: mainFeed.zoomed
            onTriggered: mainFeed.resetView()
        }
        QQC2.Menu {
            id: cameraMenu
            title: "Camera"
            enabled: tile.cameras.length > 1
            Component.onCompleted: if (tile.isPane) menu.removeMenu(cameraMenu)

            Instantiator {
                model: tile.cameras.length
                delegate: QQC2.MenuItem {
                    required property int index
                    readonly property var info: tile.cameras[index]
                    text: info ? info.name : ""
                    checkable: true
                    checked: tile.mainCamera !== null && info !== undefined && tile.mainCamera.name === info.name
                    onTriggered: tile.selectCamera(info.name)
                }
                onObjectAdded: (index, object) => cameraMenu.insertItem(index, object)
                onObjectRemoved: (index, object) => cameraMenu.removeItem(object)
            }
        }
        // Each camera but the last left in the tile can get a pane of its own.
        QQC2.Menu {
            id: paneMenu
            title: "Own Pane"
            enabled: tile.allCameras.length > 1
            Component.onCompleted: if (tile.isPane) menu.removeMenu(paneMenu)

            Instantiator {
                model: tile.allCameras.length
                delegate: QQC2.MenuItem {
                    required property int index
                    readonly property var info: tile.allCameras[index]
                    readonly property bool out: info !== undefined && tile.brokenOut.includes(info.name)
                    text: info ? info.name : ""
                    checkable: true
                    checked: out
                    enabled: out || tile.cameras.length > 1
                    onTriggered: tile.setBrokenOut(info.name, !out)
                }
                onObjectAdded: (index, object) => paneMenu.insertItem(index, object)
                onObjectRemoved: (index, object) => paneMenu.removeItem(object)
            }
        }
        QQC2.MenuItem {
            visible: tile.isPane
            height: visible ? implicitHeight : 0
            text: `Back to ${tile.printer ? tile.printer.name : "the Printer"}'s Tile`
            icon.name: "view-restore"
            onTriggered: tile.setBrokenOut(tile.pane, false)
        }
        QQC2.MenuItem {
            text: tile.consoleErrors > 0 ? `Console (${tile.consoleErrors} new error${tile.consoleErrors === 1 ? "" : "s"})` : "Console"
            icon.name: "utilities-terminal"
            onTriggered: tile.consoleRequested()
        }
        QQC2.MenuItem {
            text: "Open Web Interface"
            icon.name: "internet-services"
            onTriggered: Qt.openUrlExternally(tile.printer.webUrl)
        }
        QQC2.MenuItem {
            text: "Edit Printer…"
            icon.name: "document-edit"
            onTriggered: tile.editRequested()
        }
        // Print controls, only when turned on in Settings. Hidden menu items
        // also need no height, or they leave gaps.
        QQC2.MenuSeparator {
            visible: tile.options.print_controls === true
            height: visible ? implicitHeight : 0
        }
        QQC2.MenuItem {
            visible: tile.options.print_controls === true
            height: visible ? implicitHeight : 0
            text: tile.printState === "paused" ? "Resume" : "Pause"
            icon.name: tile.printState === "paused" ? "media-playback-start" : "media-playback-pause"
            enabled: tile.online && tile.active
            onTriggered: tile.controlRequested(tile.printState === "paused" ? "resume" : "pause")
        }
        QQC2.MenuItem {
            visible: tile.options.print_controls === true
            height: visible ? implicitHeight : 0
            text: "Cancel Print…"
            icon.name: "process-stop"
            enabled: tile.online && tile.active
            onTriggered: tile.controlRequested("cancel")
        }
        QQC2.MenuItem {
            visible: tile.options.print_controls === true
            height: visible ? implicitHeight : 0
            text: "Emergency Stop…"
            icon.name: "dialog-warning"
            enabled: tile.online
            onTriggered: tile.controlRequested("estop")
        }
        QQC2.MenuSeparator {}
        Instantiator {
            model: tile.appActions
            delegate: QQC2.MenuItem {
                required property var modelData
                action: modelData
            }
            onObjectAdded: (index, object) => menu.addItem(object)
            onObjectRemoved: (index, object) => menu.removeItem(object)
        }
    }

    // Centred in the space above the status overlay.
    QQC2.Label {
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.top: parent.top
        anchors.bottom: overlay.top
        anchors.margins: Kirigami.Units.smallSpacing
        visible: !mainFeed.hasFrame
        horizontalAlignment: Text.AlignHCenter
        verticalAlignment: Text.AlignVCenter
        wrapMode: Text.Wrap
        elide: Text.ElideRight
        color: Kirigami.Theme.disabledTextColor
        text: {
            if (!tile.printer) {
                return "";
            }
            if (tile.printer.connection === "offline") {
                return "Can't reach " + tile.printer.host + (tile.compact ? "" : "\n" + tile.printer.error);
            }
            if (tile.printer.connection === "connecting") {
                return "Connecting…";
            }
            if (!tile.mainCamera) {
                return "No camera";
            }
            return tile.mainCamera.error || "Starting camera…";
        }
    }

    // Other cameras, e.g. the U1's touchscreen mirror.
    Column {
        anchors.top: parent.top
        anchors.right: parent.right
        anchors.margins: Kirigami.Units.smallSpacing
        spacing: Kirigami.Units.smallSpacing
        visible: !tile.compact

        Repeater {
            model: tile.otherCameras.length

            Rectangle {
                id: thumb
                required property int index
                readonly property var info: tile.otherCameras[index]

                width: Math.min(tile.width * 0.22, Kirigami.Units.gridUnit * 12)
                height: width / (info ? info.aspect : 16 / 9)
                color: "black"
                border.color: Qt.rgba(1, 1, 1, 0.35)
                border.width: 1
                radius: Kirigami.Units.cornerRadius / 2

                CameraFeed {
                    anchors.fill: parent
                    anchors.margins: 1
                    info: thumb.info
                }

                MouseArea {
                    anchors.fill: parent
                    cursorShape: Qt.PointingHandCursor
                    onClicked: tile.selectCamera(thumb.info.name)
                }

                QQC2.ToolTip.visible: hover.hovered
                QQC2.ToolTip.text: thumb.info ? thumb.info.name : ""
                HoverHandler {
                    id: hover
                }
            }
        }
    }

    // Status overlay.
    Rectangle {
        id: overlay

        anchors.left: parent.left
        anchors.right: parent.right
        anchors.bottom: parent.bottom
        height: info.implicitHeight + Kirigami.Units.largeSpacing * 2
        gradient: Gradient {
            GradientStop { position: 0.0; color: Qt.rgba(0, 0, 0, 0) }
            GradientStop { position: 0.45; color: Qt.rgba(0, 0, 0, 0.6) }
            GradientStop { position: 1.0; color: Qt.rgba(0, 0, 0, 0.8) }
        }

        ColumnLayout {
            id: info

            anchors.left: parent.left
            anchors.right: parent.right
            anchors.bottom: parent.bottom
            anchors.margins: tile.tiny ? Kirigami.Units.smallSpacing : Kirigami.Units.largeSpacing
            spacing: Kirigami.Units.smallSpacing

            RowLayout {
                Layout.fillWidth: true
                spacing: Kirigami.Units.smallSpacing

                Rectangle {
                    implicitWidth: Kirigami.Units.smallSpacing * 2
                    implicitHeight: implicitWidth
                    radius: width / 2
                    color: tile.stateColor(tile.printState)
                }
                QQC2.Label {
                    Layout.fillWidth: true
                    text: tile.printer ? tile.printer.name : ""
                    font.bold: true
                    elide: Text.ElideRight
                }
                QQC2.Label {
                    visible: !tile.tiny && !tile.isPane
                    text: tile.printState
                    color: tile.stateColor(tile.printState)
                }
                QQC2.Label {
                    visible: tile.active && !tile.isPane
                    text: Math.floor((tile.status ? tile.status.progress : 0) * 100) + "%"
                    font.bold: true
                }
                // Console, with a dot for errors not yet seen.
                QQC2.ToolButton {
                    visible: !tile.tiny && !tile.isPane
                    Layout.preferredWidth: Kirigami.Units.iconSizes.small + Kirigami.Units.smallSpacing * 2
                    Layout.preferredHeight: Layout.preferredWidth
                    padding: Kirigami.Units.smallSpacing
                    icon.name: "utilities-terminal"
                    icon.width: Kirigami.Units.iconSizes.small
                    icon.height: Kirigami.Units.iconSizes.small
                    display: QQC2.AbstractButton.IconOnly
                    text: tile.consoleErrors > 0 ? `Console: ${tile.consoleErrors} new error${tile.consoleErrors === 1 ? "" : "s"}`
                                                 : "Console"
                    onClicked: tile.consoleRequested()
                    QQC2.ToolTip.text: text
                    QQC2.ToolTip.visible: hovered
                    QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay

                    Rectangle {
                        visible: tile.consoleErrors > 0
                        anchors.right: parent.right
                        anchors.top: parent.top
                        width: Kirigami.Units.smallSpacing * 2
                        height: width
                        radius: width / 2
                        color: Kirigami.Theme.negativeTextColor
                        border.color: "black"
                    }
                }
            }

            // Progress bar
            Rectangle {
                Layout.fillWidth: true
                visible: !tile.isPane && (tile.active || tile.printState === "complete")
                implicitHeight: Math.max(2, Kirigami.Units.smallSpacing)
                radius: height / 2
                color: Qt.rgba(1, 1, 1, 0.2)

                Rectangle {
                    width: parent.width * (tile.status ? tile.status.progress : 0)
                    height: parent.height
                    radius: parent.radius
                    color: tile.stateColor(tile.printState)
                }
            }

            QQC2.Label {
                Layout.fillWidth: true
                visible: !tile.isPane && !tile.compact && tile.status !== null && tile.status.filename !== ""
                text: tile.status ? tile.status.filename.replace(/^.*\//, "").replace(/\.gcode$/i, "") : ""
                elide: Text.ElideMiddle
                opacity: 0.85
            }

            // Filament: a swatch per tool or MMU gate (ringed when in use,
            // hollow when empty), then the spool or active filament.
            RowLayout {
                Layout.fillWidth: true
                visible: !tile.isPane && !tile.compact && (tile.slots.length > 0 || tile.filamentText !== "")
                spacing: Kirigami.Units.smallSpacing

                Repeater {
                    model: tile.slots.length

                    Rectangle {
                        id: swatch
                        required property int index
                        readonly property var slot: tile.slots[index]

                        implicitWidth: Kirigami.Units.iconSizes.small
                        implicitHeight: implicitWidth
                        radius: width / 2
                        color: slot && slot.loaded && slot.color ? slot.color : "transparent"
                        border.width: slot && slot.active ? 2 : 1
                        border.color: slot && slot.active ? Kirigami.Theme.highlightColor : Qt.rgba(1, 1, 1, 0.5)

                        HoverHandler {
                            id: swatchHover
                        }
                        QQC2.ToolTip.visible: swatchHover.hovered
                        QQC2.ToolTip.text: swatch.slot
                                           ? [swatch.slot.label, swatch.slot.name || swatch.slot.material,
                                              swatch.slot.loaded ? "" : "empty", swatch.slot.active ? "in use" : ""]
                                             .filter(s => s).join(" · ")
                                           : ""
                    }
                }
                Rectangle {
                    // Spoolman spool without slots: its colour alone.
                    visible: tile.slots.length === 0 && tile.spool !== null && !!tile.spool.color
                    implicitWidth: Kirigami.Units.iconSizes.small
                    implicitHeight: implicitWidth
                    radius: width / 2
                    color: tile.spool && tile.spool.color ? tile.spool.color : "transparent"
                    border.color: Qt.rgba(1, 1, 1, 0.5)
                }
                QQC2.Label {
                    Layout.fillWidth: true
                    Layout.leftMargin: Kirigami.Units.smallSpacing
                    text: tile.filamentText
                    elide: Text.ElideRight
                    opacity: 0.85
                }
            }

            RowLayout {
                Layout.fillWidth: true
                visible: !tile.isPane && !tile.tiny && tile.status !== null
                spacing: Kirigami.Units.largeSpacing

                QQC2.Label {
                    visible: tile.active
                    text: {
                        const s = tile.status;
                        if (!s) {
                            return "";
                        }
                        const parts = [tile.duration(s.print_duration)];
                        if (s.eta !== null) {
                            parts.push(tile.duration(s.eta) + " left");
                        }
                        if (!tile.compact && s.layer !== null && s.total_layers !== null) {
                            parts.push(`layer ${s.layer}/${s.total_layers}`);
                        }
                        return parts.join(" · ");
                    }
                }
                QQC2.Label {
                    visible: tile.status !== null && tile.status.message !== "" && !tile.active
                    Layout.fillWidth: true
                    text: tile.status ? tile.status.message : ""
                    elide: Text.ElideRight
                    opacity: 0.85
                }
                Item {
                    Layout.fillWidth: true
                    visible: !(tile.status !== null && tile.status.message !== "" && !tile.active)
                }
                QQC2.Label {
                    visible: !tile.compact
                    text: tile.status ? [tile.heater(tile.toolLabel(tile.status.tool), tile.status.nozzle),
                                         tile.heater("Bed", tile.status.bed),
                                         tile.options.show_chamber !== false ? tile.heater("Chamber", tile.status.chamber) : ""
                                        ].filter(s => s).join("   ") : ""
                    opacity: 0.85
                }
            }
        }
    }
}
