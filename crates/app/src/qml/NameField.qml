import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import org.kde.kirigamiaddons.formcard as FormCard

// A label over a text field, for a settings page's card: FormCard's own
// needs KDE's translations, which Kapelle doesn't load.
FormCard.AbstractFormDelegate {
    id: nameField

    property string label
    property alias value: field.text
    property alias placeholderText: field.placeholderText
    // `TextInput.Password` for a field whose text isn't to be read off the screen.
    property alias echoMode: field.echoMode

    signal editingFinished
    signal accepted

    // The cursor into the field.
    function takeFocus() {
        field.forceActiveFocus()
    }

    background: null
    focusPolicy: Qt.NoFocus

    contentItem: ColumnLayout {
        spacing: Kirigami.Units.smallSpacing

        QQC2.Label {
            textFormat: Text.PlainText
            Layout.fillWidth: true
            text: nameField.label
            elide: Text.ElideRight
        }

        QQC2.TextField {
            id: field

            Layout.fillWidth: true
            cursorDelegate: TextCursor {}
            onEditingFinished: nameField.editingFinished()
            onAccepted: nameField.accepted()
        }
    }
}
