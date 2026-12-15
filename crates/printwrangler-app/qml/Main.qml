import QtCore
import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import QtQuick.Window
import org.kde.kirigami as Kirigami
import org.printwrangler.app

Kirigami.ApplicationWindow {
    id: root

    width: 1280
    height: 760
    minimumWidth: 200
    minimumHeight: 120
    title: "PrintWrangler"

    Backend {
        id: appBackend
    }

    readonly property var appState: appBackend.stateJson ? JSON.parse(appBackend.stateJson)
                                                         : ({ printers: [], discovered: [], configPath: "",
                                                              persist: true, saveError: "", version: "",
                                                              options: {}, toast: { seq: 0 } })
    readonly property var printers: appState.printers
    readonly property var options: appState.options || ({})

    // Results of print controls and similar, e.g. "Paused Voron".
    property int toastSeen: 0
    onAppStateChanged: {
        const t = appState.toast;
        if (t && t.seq > toastSeen) {
            toastSeen = t.seq;
            showPassiveNotification(t.text, t.error ? "long" : "short");
        }
    }
    readonly property bool fullScreen: visibility === Window.FullScreen

    // Window size, full screen and per-printer view choices, kept between runs.
    Settings {
        id: viewSettings
        location: StandardPaths.writableLocation(StandardPaths.StateLocation) + "/view.ini"
        property int windowWidth: 1280
        property int windowHeight: 760
        property bool fullScreen: false
        // JSON: printer key -> { crop, camera, views, panes: [webcam names] };
        // "<key>#<webcam>" -> { crop, views } for a broken-out camera's pane.
        property string tiles: "{}"
    }

    // What tiles use to read and write their remembered choices.
    QtObject {
        id: tileMemory

        property var tiles: {
            try {
                return JSON.parse(viewSettings.tiles);
            } catch (e) {
                return {};
            }
        }
        function get(key) {
            return tiles[key] || {};
        }
        function set(key, field, value) {
            const all = Object.assign({}, tiles);
            all[key] = Object.assign({}, all[key] || {}, { [field]: value });
            tiles = all;
            viewSettings.tiles = JSON.stringify(all);
        }
    }

    Component.onCompleted: Qt.callLater(() => {
        root.width = viewSettings.windowWidth;
        root.height = viewSettings.windowHeight;
        if (viewSettings.fullScreen) {
            root.showFullScreen();
        }
        root.restored = true;
    })
    // Saved as it changes (debounced), since quitting doesn't always close the window first.
    property bool restored: false
    onWidthChanged: saveTimer.restart()
    onHeightChanged: saveTimer.restart()
    onVisibilityChanged: saveTimer.restart()
    Timer {
        id: saveTimer
        interval: 500
        onTriggered: {
            if (!root.restored || root.visibility === Window.Hidden || root.visibility === Window.Minimized) {
                return;
            }
            if (root.visibility === Window.Windowed) {
                viewSettings.windowWidth = root.width;
                viewSettings.windowHeight = root.height;
            }
            viewSettings.fullScreen = root.fullScreen;
        }
    }

    function toggleFullScreen() {
        if (root.fullScreen) {
            root.showNormal();
        } else {
            root.showFullScreen();
        }
    }

    function openSettings(editKey) {
        while (pageStack.layers.depth > 1) {
            pageStack.layers.pop();
        }
        pageStack.layers.push(settingsPage, { editKey: editKey || "" });
    }

    // The console panel, for the printer with this key.
    // The console is one more tile in the grid, right after its printer's,
    // so it never covers a camera.
    property string consoleKey: ""
    readonly property bool consoleOpen: consoleKey !== ""
    function openConsole(key) {
        if (consoleKey === key) {
            closeConsole(); // the tile's console button toggles it
            return;
        }
        if (consoleKey !== "") {
            appBackend.command(JSON.stringify({ type: "console", key: consoleKey, open: false }));
        }
        consoleKey = key;
        appBackend.command(JSON.stringify({ type: "console", key: key, open: true }));
        Qt.callLater(consolePanel.focusInput);
    }
    function closeConsole() {
        if (consoleKey !== "") {
            appBackend.command(JSON.stringify({ type: "console", key: consoleKey, open: false }));
        }
        consoleKey = "";
    }

    // Print controls: cancelling and emergency stops ask first.
    function control(key, action) {
        if (action === "cancel" || action === "estop") {
            confirmDialog.key = key;
            confirmDialog.action = action;
            confirmDialog.open();
        } else {
            appBackend.command(JSON.stringify({ type: "control", key: key, action: action }));
        }
    }
    function printerName(key) {
        const p = printers.find(p => p.key === key);
        return p ? p.name : key;
    }

    function openAbout() {
        while (pageStack.layers.depth > 1) {
            pageStack.layers.pop();
        }
        pageStack.layers.push(aboutPage);
    }

    readonly property Kirigami.Action addAction: Kirigami.Action {
        text: "Add Printer…"
        icon.name: "list-add"
        onTriggered: root.openSettings("+")
    }
    readonly property Kirigami.Action settingsAction: Kirigami.Action {
        text: "Settings…"
        icon.name: "configure"
        onTriggered: root.openSettings("")
    }
    readonly property Kirigami.Action fullScreenAction: Kirigami.Action {
        text: root.fullScreen ? "Exit Full Screen" : "Full Screen"
        icon.name: root.fullScreen ? "view-restore" : "view-fullscreen"
        onTriggered: root.toggleFullScreen()
    }
    readonly property Kirigami.Action aboutAction: Kirigami.Action {
        text: "About PrintWrangler"
        icon.name: "help-about"
        displayHint: Kirigami.DisplayHint.AlwaysHide
        onTriggered: root.openAbout()
    }
    readonly property Kirigami.Action quitAction: Kirigami.Action {
        text: "Quit"
        icon.name: "application-exit"
        displayHint: Kirigami.DisplayHint.AlwaysHide
        onTriggered: Qt.quit()
    }

    Shortcut {
        sequences: [StandardKey.FullScreen, "F11"]
        onActivated: root.toggleFullScreen()
    }
    Shortcut {
        sequences: [StandardKey.Preferences, "Ctrl+,"]
        onActivated: root.openSettings("")
    }
    Shortcut {
        sequences: [StandardKey.Quit]
        onActivated: Qt.quit()
    }
    Shortcut {
        sequence: "Esc"
        enabled: root.consoleOpen || root.pageStack.layers.depth > 1 || root.fullScreen
        onActivated: {
            if (root.pageStack.layers.depth === 1 && root.consoleOpen) {
                root.closeConsole();
            } else if (root.pageStack.layers.depth > 1) {
                root.pageStack.layers.pop();
            } else {
                root.showNormal();
            }
        }
    }

    Kirigami.PromptDialog {
        id: confirmDialog

        property string key: ""
        property string action: ""

        title: action === "estop" ? `Emergency stop ${root.printerName(key)}?` : `Cancel the print on ${root.printerName(key)}?`
        subtitle: action === "estop"
                  ? "Klipper shuts down at once: heaters and motors turn off and any print is lost. The printer needs a firmware restart afterwards."
                  : "The print stops and can't be resumed."
        standardButtons: Kirigami.Dialog.NoButton
        customFooterActions: [
            Kirigami.Action {
                text: confirmDialog.action === "estop" ? "Emergency Stop" : "Cancel Print"
                icon.name: confirmDialog.action === "estop" ? "dialog-warning" : "process-stop"
                onTriggered: {
                    appBackend.command(JSON.stringify({ type: "control", key: confirmDialog.key, action: confirmDialog.action }));
                    confirmDialog.close();
                }
            },
            Kirigami.Action {
                text: "Keep Printing"
                icon.name: "dialog-cancel"
                onTriggered: confirmDialog.close()
            }
        ]
    }

    Component {
        id: settingsPage
        SettingsPage {
            appState: root.appState
            backend: appBackend
        }
    }

    Component {
        id: aboutPage
        Kirigami.AboutPage {
            aboutData: ({
                displayName: "PrintWrangler",
                productName: "printwrangler",
                componentName: "printwrangler",
                programLogo: "qrc:/printwrangler/icon.svg",
                shortDescription: "Watch your Klipper printers' cameras and progress at once",
                version: root.appState.version,
                desktopFileName: "org.printwrangler.PrintWrangler",
                otherText: "Works with any printer running Moonraker, including Mainsail and Fluidd setups and the Snapmaker U1.",
                copyrightStatement: "© 2026 Aleblazer",
                homepage: "https://github.com/Aleblazer/printwrangler",
                bugAddress: "https://github.com/Aleblazer/printwrangler/issues",
                authors: [{ name: "Aleblazer", task: "", emailAddress: "", webAddress: "", ocsUsername: "" }],
                credits: [],
                translators: [],
                licenses: [{ name: "MIT License", spdx: "MIT", text: root.appState.license || "" }]
            })
        }
    }

    pageStack.initialPage: Kirigami.Page {
        id: wallPage

        padding: 0
        globalToolBarStyle: Kirigami.ApplicationHeaderStyle.None

        // The toolbar shows while the pointer moves and hides when it rests,
        // so the cameras get the whole window.
        property bool chromeShown: chromeHover.hovered || pointerRecentlyMoved || root.printers.length === 0
        property bool pointerRecentlyMoved: false

        HoverHandler {
            id: wallHover
            onPointChanged: {
                wallPage.pointerRecentlyMoved = true;
                hideTimer.restart();
            }
        }
        TapHandler {
            acceptedDevices: PointerDevice.TouchScreen
            onTapped: {
                wallPage.pointerRecentlyMoved = true;
                hideTimer.restart();
            }
        }
        Timer {
            id: hideTimer
            interval: 2500
            onTriggered: wallPage.pointerRecentlyMoved = false
        }

        Item {
            id: wall

            anchors.fill: parent
            anchors.margins: spacing

            readonly property real spacing: Kirigami.Units.smallSpacing
            // Grid order: each printer's tile, then its broken-out camera panes,
            // then the console if it's for that printer.
            readonly property var layout: {
                const printerSlots = [], panes = [];
                let consoleSlot = -1, slot = 0;
                root.printers.forEach((p, i) => {
                    printerSlots.push(slot++);
                    for (const name of tileMemory.get(p.key).panes || []) {
                        const cam = p.cameras.find(c => c.name === name);
                        // Kept in place while the printer connects, so the
                        // layout doesn't jump once its cameras are known.
                        if (cam || p.connection !== "online") {
                            panes.push({ printer: i, camera: name, slot: slot++, aspect: cam ? cam.aspect : 16 / 9 });
                        }
                    }
                    if (p.key === root.consoleKey) {
                        consoleSlot = slot++;
                    }
                });
                return { printerSlots: printerSlots, panes: panes, consoleSlot: consoleSlot, count: slot };
            }
            readonly property int count: layout.count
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
                for (const pane of layout.panes) {
                    sum += pane.aspect;
                    n++;
                }
                return n > 0 ? sum / n : 16 / 9;
            }
            readonly property int columns: Math.max(1, appBackend.gridColumns(count, width, height, aspect, spacing))
            readonly property int rows: Math.max(1, Math.ceil(count / columns))
            readonly property real cellWidth: (width - spacing * (columns - 1)) / columns
            readonly property real cellHeight: (height - spacing * (rows - 1)) / rows

            // Grid cells are placed by hand rather than with a Grid, so opening
            // the console moves tiles instead of recreating them.
            function cellX(slot) {
                return (slot % columns) * (cellWidth + spacing);
            }
            function cellY(slot) {
                return Math.floor(slot / columns) * (cellHeight + spacing);
            }

            Repeater {
                // By count, so tiles survive each state update.
                model: root.printers.length

                PrinterTile {
                    required property int index
                    readonly property int slot: wall.layout.printerSlots[index] ?? index
                    x: wall.cellX(slot)
                    y: wall.cellY(slot)
                    width: wall.cellWidth
                    height: wall.cellHeight
                    printer: root.printers[index]
                    backend: appBackend
                    viewMemory: tileMemory
                    appActions: [root.settingsAction, root.fullScreenAction]
                    options: root.options
                    onEditRequested: root.openSettings(printer.key)
                    onConsoleRequested: root.openConsole(printer.key)
                    onControlRequested: action => root.control(printer.key, action)
                }
            }

            // Cameras broken out of their printer's tile.
            Repeater {
                model: wall.layout.panes.length

                PrinterTile {
                    required property int index
                    readonly property var entry: wall.layout.panes[index]
                    x: entry ? wall.cellX(entry.slot) : 0
                    y: entry ? wall.cellY(entry.slot) : 0
                    width: wall.cellWidth
                    height: wall.cellHeight
                    printer: entry ? root.printers[entry.printer] : null
                    pane: entry ? entry.camera : ""
                    backend: appBackend
                    viewMemory: tileMemory
                    appActions: [root.settingsAction, root.fullScreenAction]
                    options: root.options
                    onEditRequested: root.openSettings(printer.key)
                    onConsoleRequested: root.openConsole(printer.key)
                    onControlRequested: action => root.control(printer.key, action)
                }
            }

            Rectangle {
                id: consoleTile

                visible: wall.layout.consoleSlot >= 0
                x: wall.cellX(wall.layout.consoleSlot)
                y: wall.cellY(wall.layout.consoleSlot)
                width: wall.cellWidth
                height: wall.cellHeight
                clip: true
                color: Kirigami.Theme.backgroundColor
                Kirigami.Theme.colorSet: Kirigami.Theme.Window
                Kirigami.Theme.inherit: false

                ConsolePanel {
                    id: consolePanel
                    anchors.fill: parent
                    printer: root.printers.find(p => p.key === root.consoleKey) || null
                    backend: appBackend
                    canSend: root.options.console_commands === true
                    canControl: root.options.print_controls === true
                    onControlRequested: action => root.control(root.consoleKey, action)
                    onCloseRequested: root.closeConsole()
                }
            }

            Kirigami.PlaceholderMessage {
                anchors.centerIn: parent
                width: parent.width - Kirigami.Units.gridUnit * 4
                visible: wall.count === 0
                icon.source: "qrc:/printwrangler/icon.svg"
                text: "No printers yet"
                explanation: "Add a printer running Moonraker (Mainsail, Fluidd or a Snapmaker U1). Printers on your network are found for you."
                helpfulAction: root.addAction
            }
        }

        // Floating toolbar.
        Rectangle {
            id: chrome

            anchors.top: parent.top
            anchors.left: parent.left
            anchors.right: parent.right
            height: bar.implicitHeight + Kirigami.Units.smallSpacing * 2
            opacity: wallPage.chromeShown ? 1 : 0
            visible: opacity > 0
            Behavior on opacity {
                NumberAnimation {
                    duration: Kirigami.Units.longDuration
                }
            }
            gradient: Gradient {
                GradientStop { position: 0.0; color: Qt.rgba(0, 0, 0, 0.75) }
                GradientStop { position: 1.0; color: Qt.rgba(0, 0, 0, 0.35) }
            }

            Kirigami.Theme.colorSet: Kirigami.Theme.Complementary
            Kirigami.Theme.inherit: false

            HoverHandler {
                id: chromeHover
            }

            RowLayout {
                id: bar

                anchors.fill: parent
                anchors.leftMargin: Kirigami.Units.largeSpacing
                anchors.rightMargin: Kirigami.Units.smallSpacing
                spacing: Kirigami.Units.largeSpacing

                Kirigami.Icon {
                    source: "qrc:/printwrangler/icon.svg"
                    implicitWidth: Kirigami.Units.iconSizes.smallMedium
                    implicitHeight: implicitWidth
                }
                QQC2.Label {
                    text: {
                        const n = root.printers.length;
                        const printing = root.printers.filter(p => p.status && p.status.state === "printing").length;
                        const offline = root.printers.filter(p => p.connection === "offline").length;
                        const parts = [n === 1 ? "1 printer" : `${n} printers`];
                        if (printing > 0) {
                            parts.push(`${printing} printing`);
                        }
                        if (offline > 0) {
                            parts.push(`${offline} offline`);
                        }
                        return parts.join(" · ");
                    }
                    elide: Text.ElideRight
                    Layout.minimumWidth: 0
                    Layout.maximumWidth: implicitWidth
                }
                Kirigami.ActionToolBar {
                    Layout.fillWidth: true
                    Layout.minimumWidth: 0
                    alignment: Qt.AlignRight
                    actions: [root.addAction, root.settingsAction, root.fullScreenAction,
                              root.aboutAction, root.quitAction]
                }
            }
        }
    }
}
