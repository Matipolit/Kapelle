import QtQuick
import QtQuick.Controls as QQC2
import org.kde.kirigami as Kirigami
import kapelle

// The files attached to a user message, under what it says: a chip each,
// with its name and size. A click opens the file with the app the system
// has for it, when it is on this computer.
ChatRow {
    id: row

    readonly property var files: extra && extra.files ? extra.files : []

    // `path` as a file:// URL, each part of it escaped.
    function fileUrl(path) {
        return "file://" + path.split("/").map(encodeURIComponent).join("/")
    }

    Flow {
        width: parent.width
        spacing: Kirigami.Units.smallSpacing

        Repeater {
            model: row.files

            Kirigami.Chip {
                id: chip

                required property var modelData

                text: modelData.name + " · " + modelData.size
                icon.name: "mail-attachment"
                checkable: false
                closable: false
                onClicked: Qt.openUrlExternally(row.fileUrl(chip.modelData.path))

                QQC2.ToolTip.text: chip.modelData.path
                QQC2.ToolTip.visible: hovered
                QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay
            }
        }
    }
}
