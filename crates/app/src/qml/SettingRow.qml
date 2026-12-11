import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import org.kde.kirigamiaddons.formcard as FormCard

// A settings card's row: what it sets on the left, the control (the
// row's child) on the right, as in the system's own settings.
FormCard.AbstractFormDelegate {
    id: row

    default property alias control: layout.data

    background: null
    focusPolicy: Qt.NoFocus

    contentItem: RowLayout {
        id: layout

        spacing: Kirigami.Units.largeSpacing

        QQC2.Label {
            Layout.fillWidth: true
            textFormat: Text.PlainText
            text: row.text
            elide: Text.ElideRight
        }
    }
}
