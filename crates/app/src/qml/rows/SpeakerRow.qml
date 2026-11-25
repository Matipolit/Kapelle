import QtQuick
import QtQuick.Controls as QQC2
import org.kde.kirigami as Kirigami

// Who the rows below are from.
ChatRow {
    id: row

    verticalPadding: 0
    implicitHeight: label.implicitHeight + Kirigami.Units.largeSpacing * 1.5

    QQC2.Label {
        textFormat: Text.PlainText
        id: label

        y: Kirigami.Units.largeSpacing
        width: parent.width
        text: row.text
        font.bold: true
        color: row.text === "You" ? Kirigami.Theme.textColor : Kirigami.Theme.highlightColor
    }
}
