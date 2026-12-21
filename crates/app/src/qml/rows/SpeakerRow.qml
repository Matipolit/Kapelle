import QtQuick
import QtQuick.Controls as QQC2
import org.kde.kirigami as Kirigami

// Who the rows below are from.
ChatRow {
    id: row

    verticalPadding: 0
    implicitHeight: label.implicitHeight + Kirigami.Units.largeSpacing * 1.5
    // A message's stripe begins with its name, not in the gap above it.
    stripeTop: Kirigami.Units.largeSpacing

    QQC2.Label {
        textFormat: Text.PlainText
        id: label

        y: Kirigami.Units.largeSpacing
        width: parent.width
        text: row.stripe === "user" ? row.text.toUpperCase() : row.text
        font: row.stripe === "user"
            ? Qt.font({ family: "monospace", pointSize: row.plainFont.pointSize * 0.75, bold: true })
            : Qt.font({ family: row.plainFont.family, pointSize: row.plainFont.pointSize * 0.82, bold: true })
        color: Kirigami.Theme.disabledTextColor
    }
}
