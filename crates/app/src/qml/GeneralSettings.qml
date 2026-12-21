import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import org.kde.kirigamiaddons.formcard as FormCard
import kapelle

// The text's size (of the chat, the composer and the reader) and which
// usage meters the sidebar shows. Every change applies at once.
FormCard.FormCardPage {
    id: page

    required property var session

    readonly property int systemSize: Math.round(Kirigami.Theme.defaultFont.pointSize)
    // 0 for the system's size.
    readonly property var sizes: {
        const list = [{ text: "System (" + systemSize + " pt)", size: 0 }]
        for (let size = 7; size <= 24; size++)
            list.push({ text: size + " pt", size: size })
        return list
    }

    title: "General"

    // The box is set, not bound: choosing in it would break a binding.
    function showTextSize() {
        sizeBox.currentIndex = Math.max(0, sizes.findIndex(entry => entry.size === Math.max(0, page.session.textSize)))
    }
    Component.onCompleted: Qt.callLater(showTextSize)
    onSizesChanged: Qt.callLater(showTextSize)
    Connections {
        target: page.session

        function onSettingsChanged() {
            Qt.callLater(page.showTextSize)
        }
    }

    FormCard.FormCard {
        Layout.topMargin: Kirigami.Units.largeSpacing

        SettingRow {
            text: "Text size"

            QQC2.ComboBox {
                id: sizeBox

                model: page.sizes
                textRole: "text"
                implicitContentWidthPolicy: QQC2.ComboBox.WidestText
                onActivated: Backend.setTextSize(page.sizes[currentIndex].size)
            }
        }

        FormCard.FormDelegateSeparator {}

        FormCard.FormSwitchDelegate {
            text: "Use Plasma colours"
            description: "Keep the system KDE Plasma colour scheme instead of Kapelle's Swiss Signal palette."
            checked: page.session.usePlasmaColors
            onToggled: Backend.setUsePlasmaColors(checked)
        }
    }

    FormCard.FormHeader {
        title: "Usage meter"
    }

    FormCard.FormCard {
        FormCard.FormSwitchDelegate {
            text: "Claude"
            leading: Kirigami.Icon {
                source: "qrc:/kapelle/icons/claude.svg"
                implicitWidth: Kirigami.Units.iconSizes.smallMedium
                implicitHeight: Kirigami.Units.iconSizes.smallMedium
            }
            checked: page.session.showClaudeUsage
            onToggled: Backend.setUsageShown("claude", checked)
        }

        FormCard.FormSwitchDelegate {
            text: "Codex"
            leading: Kirigami.Icon {
                source: "qrc:/kapelle/icons/codex.svg"
                implicitWidth: Kirigami.Units.iconSizes.smallMedium
                implicitHeight: Kirigami.Units.iconSizes.smallMedium
            }
            checked: page.session.showCodexUsage
            onToggled: Backend.setUsageShown("codex", checked)
        }

        FormCard.FormSwitchDelegate {
            text: "Antigravity"
            leading: Kirigami.Icon {
                source: "qrc:/kapelle/icons/antigravity.svg"
                implicitWidth: Kirigami.Units.iconSizes.smallMedium
                implicitHeight: Kirigami.Units.iconSizes.smallMedium
            }
            checked: page.session.showAntigravityUsage
            onToggled: Backend.setUsageShown("antigravity", checked)
        }
    }
}
