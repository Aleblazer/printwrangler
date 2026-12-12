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
    // Webcam name -> { rotation, flip_horizontal, flip_vertical }, each only
    // where it differs from Moonraker's setting.
    property var overrides: ({})
    // The config being edited, so fields this dialog doesn't show are kept.
    property var original: ({})

    signal saveRequested(int index, var config)

    title: index < 0 ? "Add Printer" : "Edit Printer"
    padding: Kirigami.Units.largeSpacing
    preferredWidth: Kirigami.Units.gridUnit * 28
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
        original = config;
        overrides = JSON.parse(JSON.stringify(config.cameras || {}));
        httpsBox.checked = config.https === true;
        untrustedBox.checked = config.allow_untrusted_certificate === true;
        keyField.text = config.api_key || "";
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

    // What a camera looks like now: this dialog's override, else Moonraker's.
    function effective(cam) {
        const o = overrides[cam.name] || {};
        return {
            rotation: o.rotation !== undefined ? o.rotation : cam.rotation,
            flipH: o.flip_horizontal !== undefined ? o.flip_horizontal : cam.flipH,
            flipV: o.flip_vertical !== undefined ? o.flip_vertical : cam.flipV
        };
    }
    function setOverride(cam, field, value, moonraker) {
        const all = Object.assign({}, overrides);
        const o = Object.assign({}, all[cam.name] || {});
        if (value === moonraker) {
            delete o[field];
        } else {
            o[field] = value;
        }
        if (Object.keys(o).length === 0) {
            delete all[cam.name];
        } else {
            all[cam.name] = o;
        }
        overrides = all;
    }

    onAccepted: {
        const config = Object.assign({}, original, { host: hostField.text.trim(), hidden_cameras: hidden });
        for (const field of ["name", "moonraker_port", "web_port", "api_key", "https",
                             "allow_untrusted_certificate", "cameras"]) {
            delete config[field];
        }
        if (nameField.text.trim() !== "") {
            config.name = nameField.text.trim();
        }
        if (port(moonrakerField.text) !== null) {
            config.moonraker_port = port(moonrakerField.text);
        }
        if (port(webField.text) !== null) {
            config.web_port = port(webField.text);
        }
        if (httpsBox.checked) {
            config.https = true;
            if (untrustedBox.checked) {
                config.allow_untrusted_certificate = true;
            }
        }
        if (keyField.text.trim() !== "") {
            config.api_key = keyField.text.trim();
        }
        if (Object.keys(overrides).length > 0) {
            config.cameras = overrides;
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
            placeholderText: httpsBox.checked ? "443" : "7125"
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
            Kirigami.FormData.label: "Security"
        }
        QQC2.CheckBox {
            id: httpsBox
            Kirigami.FormData.label: "Connection:"
            text: "Use HTTPS"
        }
        QQC2.CheckBox {
            id: untrustedBox
            enabled: httpsBox.checked
            text: "Allow an untrusted certificate"
            QQC2.ToolTip.text: "For printers behind a reverse proxy with a self-signed certificate. The connection is still encrypted, but PrintWrangler can't tell it's really your printer."
            QQC2.ToolTip.visible: hovered
            QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay
        }
        Kirigami.PasswordField {
            id: keyField
            Kirigami.FormData.label: "API key:"
            placeholderText: "Only if Moonraker asks for one"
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

            RowLayout {
                id: camRow
                required property var modelData
                readonly property var shown: dialog.effective(modelData)
                spacing: Kirigami.Units.smallSpacing

                QQC2.CheckBox {
                    Layout.fillWidth: true
                    text: camRow.modelData.name
                    checked: !dialog.hidden.includes(camRow.modelData.name)
                    onToggled: {
                        const name = camRow.modelData.name;
                        const h = dialog.hidden.filter(n => n !== name);
                        if (!checked) {
                            h.push(name);
                        }
                        dialog.hidden = h;
                    }
                }
                QQC2.ComboBox {
                    id: rotationBox
                    model: ["0°", "90°", "180°", "270°"]
                    currentIndex: camRow.shown.rotation / 90
                    onActivated: i => dialog.setOverride(camRow.modelData, "rotation", i * 90, camRow.modelData.rotation)
                    QQC2.ToolTip.text: "Rotate clockwise"
                    QQC2.ToolTip.visible: hovered
                    QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay
                }
                QQC2.ToolButton {
                    icon.name: "object-flip-horizontal"
                    text: "Flip Horizontally"
                    display: QQC2.AbstractButton.IconOnly
                    checkable: true
                    checked: camRow.shown.flipH
                    onToggled: dialog.setOverride(camRow.modelData, "flip_horizontal", checked, camRow.modelData.flipH)
                    QQC2.ToolTip.text: text
                    QQC2.ToolTip.visible: hovered
                    QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay
                }
                QQC2.ToolButton {
                    icon.name: "object-flip-vertical"
                    text: "Flip Vertically"
                    display: QQC2.AbstractButton.IconOnly
                    checkable: true
                    checked: camRow.shown.flipV
                    onToggled: dialog.setOverride(camRow.modelData, "flip_vertical", checked, camRow.modelData.flipV)
                    QQC2.ToolTip.text: text
                    QQC2.ToolTip.visible: hovered
                    QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay
                }
            }
        }
        QQC2.Label {
            visible: dialog.webcams.length > 0
            text: "Rotation and flips start from what's set in Moonraker; changes here apply only to PrintWrangler."
            wrapMode: Text.Wrap
            Layout.maximumWidth: Kirigami.Units.gridUnit * 18
            font: Kirigami.Theme.smallFont
            color: Kirigami.Theme.disabledTextColor
        }
    }
}
