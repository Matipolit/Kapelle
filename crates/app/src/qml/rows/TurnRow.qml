import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

// Where a turn begins: a line across with the time it began.
ChatRow {
    id: row

    // `14:02` today, `Mon 14:02` within the week, the date before that.
    function when(ms) {
        const at = new Date(Number(ms))
        const now = new Date()
        const day = d => new Date(d.getFullYear(), d.getMonth(), d.getDate()).getTime()
        const days = Math.round((day(now) - day(at)) / 86400000)
        if (days === 0)
            return Qt.formatTime(at, "hh:mm")
        if (days > 0 && days < 7)
            return Qt.formatDateTime(at, "ddd hh:mm")
        if (at.getFullYear() === now.getFullYear())
            return Qt.formatDateTime(at, "d MMM hh:mm")
        return Qt.formatDateTime(at, "d MMM yyyy hh:mm")
    }

    verticalPadding: Kirigami.Units.largeSpacing

    RowLayout {
        width: parent.width
        spacing: Kirigami.Units.largeSpacing

        Kirigami.Separator {
            Layout.fillWidth: true
        }

        QQC2.Label {
            textFormat: Text.PlainText
            text: row.when(row.text)
            color: Kirigami.Theme.disabledTextColor
            font: row.smallFont
        }

        Kirigami.Separator {
            Layout.fillWidth: true
        }
    }
}
