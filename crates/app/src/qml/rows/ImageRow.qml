import QtQuick
import QtQuick.Controls as QQC2
import org.kde.kirigami as Kirigami
import kapelle

// An image that the agent showed with Markdown, on its project's machine.
// The service reads it; until then, and when it can't be shown, a line
// says so.
ChatRow {
    id: row

    property string url: ""
    property string problem: ""
    // The file to open in another app; "" when it can't be, as on another machine.
    property string path: ""
    // Never taller than about this, never larger than it is.
    readonly property real maxHeight: Kirigami.Units.gridUnit * 24

    function load() {
        const known = Backend.image(row.text)
        row.url = known.url ?? ""
        row.problem = known.problem ?? ""
        row.path = Backend.imagePath(row.text)
    }

    Component.onCompleted: load()
    onTextChanged: load()

    Connections {
        target: Backend.session

        function onImageReady(target, url, problem) {
            if (target === row.text) {
                row.url = url
                row.problem = problem
            }
        }
    }

    Image {
        id: picture

        readonly property real aspect: sourceSize.width > 0 ? sourceSize.height / sourceSize.width : 0

        visible: row.url !== ""
        source: row.url
        asynchronous: true
        fillMode: Image.PreserveAspectFit
        width: aspect > 0 ? Math.min(parent.width, sourceSize.width, row.maxHeight / aspect) : 0
        height: width * aspect

        HoverHandler {
            id: hover
            cursorShape: row.path !== "" ? Qt.PointingHandCursor : Qt.ArrowCursor
        }

        TapHandler {
            enabled: row.path !== ""
            onTapped: Qt.openUrlExternally("file://" + encodeURI(row.path))
        }

        QQC2.ToolTip.text: row.title !== "" ? row.title : row.text
        QQC2.ToolTip.visible: hover.hovered
        QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay
    }

    QQC2.Label {
        visible: row.url === ""
        width: parent.width
        textFormat: Text.PlainText
        wrapMode: Text.Wrap
        text: row.problem !== "" ? row.text + " " + row.problem + "." : "Loading " + row.text + "…"
        color: Kirigami.Theme.disabledTextColor
        font: row.smallFont
    }
}
