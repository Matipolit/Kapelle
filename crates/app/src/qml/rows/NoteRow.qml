import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

// Something Kapelle says of the thread itself: an error, or a notice such
// as "Stopped." A notice of something under way (compacting) turns while
// it runs.
ChatRow {
    id: row

    readonly property bool error: row.kind === "error"

    RowLayout {
        width: parent.width
        spacing: Kirigami.Units.smallSpacing

        Kirigami.Icon {
            Layout.alignment: Qt.AlignTop
            visible: row.error
            source: "dialog-error"
            implicitWidth: Kirigami.Units.iconSizes.small
            implicitHeight: Kirigami.Units.iconSizes.small
        }

        QQC2.BusyIndicator {
            Layout.alignment: Qt.AlignTop
            visible: row.streaming
            running: visible
            implicitWidth: Kirigami.Units.iconSizes.small
            implicitHeight: Kirigami.Units.iconSizes.small
        }

        QQC2.Label {
            Layout.fillWidth: true
            text: row.text
            textFormat: Text.PlainText
            wrapMode: Text.Wrap
            color: row.error ? Kirigami.Theme.negativeTextColor : Kirigami.Theme.disabledTextColor
            font: Qt.font({ family: row.plainFont.family, pointSize: row.plainFont.pointSize, italic: !row.error })
        }
    }
}
