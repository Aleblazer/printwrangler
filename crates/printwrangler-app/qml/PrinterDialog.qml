import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

// Adds or edits one printer.
Kirigami.Dialog {
    id: dialog

    property var printers: []
    // Index into `printers`, or -1 for a new printer.
    property int index: -1
    readonly property var printer: index >= 0 ? printers[index] : null
    readonly property var webcams: printer ? printer.webcams : []
    property var hidden: []

    signal saveRequested(int index, var config)

    title: index < 0 ? "Add Printer" : "Edit Printer"
    padding: Kirigami.Units.largeSpacing
    preferredWidth: Kirigami.Units.gridUnit * 24
    standardButtons: Kirigami.Dialog.Save | Kirigami.Dialog.Cancel

    function openNew() {
        index = -1;
        fill({ host: "" });
        open();
        hostField.forceActiveFocus();
    }
    function openFor(i) {
        index = i;
        fill(printers[i].config);
        open();
    }
    function fill(config) {
        nameField.text = config.name || "";
        hostField.text = config.host || "";
        moonrakerField.text = config.moonraker_port ? String(config.moonraker_port) : "";
        webField.text = config.web_port ? String(config.web_port) : "";
        hidden = (config.hidden_cameras || []).slice();
    }
    function port(text) {
        const n = parseInt(text, 10);
        return n > 0 && n < 65536 ? n : null;
    }

    onAccepted: {
        const config = { host: hostField.text.trim(), hidden_cameras: hidden };
        if (nameField.text.trim() !== "") {
            config.name = nameField.text.trim();
        }
        if (port(moonrakerField.text) !== null) {
            config.moonraker_port = port(moonrakerField.text);
        }
        if (port(webField.text) !== null) {
            config.web_port = port(webField.text);
        }
        saveRequested(index, config);
    }

    Component.onCompleted: {
        const save = standardButton(Kirigami.Dialog.Save);
        if (save) {
            save.enabled = Qt.binding(() => hostField.text.trim() !== "");
        }
    }

    Kirigami.FormLayout {
        QQC2.TextField {
            id: hostField
            Kirigami.FormData.label: "Address:"
            placeholderText: "voron.local or 192.168.1.20"
            onAccepted: if (text.trim() !== "") dialog.accept()
        }
        QQC2.TextField {
            id: nameField
            Kirigami.FormData.label: "Name:"
            placeholderText: hostField.text.trim() || "Same as the address"
        }

        Kirigami.Separator {
            Kirigami.FormData.isSection: true
            Kirigami.FormData.label: "Ports"
        }
        QQC2.TextField {
            id: moonrakerField
            Kirigami.FormData.label: "Moonraker:"
            placeholderText: "7125"
            inputMethodHints: Qt.ImhDigitsOnly
            validator: IntValidator { bottom: 1; top: 65535 }
        }
        QQC2.TextField {
            id: webField
            Kirigami.FormData.label: "Web interface:"
            placeholderText: "80"
            inputMethodHints: Qt.ImhDigitsOnly
            validator: IntValidator { bottom: 1; top: 65535 }
        }

        Kirigami.Separator {
            Kirigami.FormData.isSection: true
            Kirigami.FormData.label: "Cameras"
        }
        QQC2.Label {
            visible: dialog.webcams.length === 0
            text: dialog.index < 0 ? "Cameras can be chosen once the printer is connected."
                                   : "This printer has no cameras set up in Moonraker."
            wrapMode: Text.Wrap
            Layout.maximumWidth: Kirigami.Units.gridUnit * 16
            color: Kirigami.Theme.disabledTextColor
        }
        Repeater {
            model: dialog.webcams

            QQC2.CheckBox {
                required property string modelData
                text: modelData
                checked: !dialog.hidden.includes(modelData)
                onToggled: {
                    const h = dialog.hidden.filter(n => n !== modelData);
                    if (!checked) {
                        h.push(modelData);
                    }
                    dialog.hidden = h;
                }
            }
        }
    }
}
