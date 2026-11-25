import QtQuick
import org.kde.kirigami as Kirigami

// What every row of the chat is: as wide as the list, set in by its depth,
// with the model's roles as properties.
Item {
    id: row

    required property string row_id
    required property string item
    required property string kind
    required property int depth
    required property string text
    required property string lang
    required property string title
    required property string status
    required property string tool
    required property bool openable
    required property bool open
    required property bool streaming
    required property var extra

    // The row's content goes here.
    default property alias content: body.data
    property real verticalPadding: Kirigami.Units.smallSpacing
    // The room left and right of the content.
    property real sideMargin: Kirigami.Units.largeSpacing * 2

    // The system's fixed-width font, for code and commands.
    readonly property font fixedFont: Qt.font({ family: "monospace", pointSize: Kirigami.Theme.defaultFont.pointSize })

    width: ListView.view ? ListView.view.width : 0
    implicitHeight: body.childrenRect.height + verticalPadding * 2

    Item {
        id: body

        anchors.left: parent.left
        anchors.right: parent.right
        anchors.top: parent.top
        anchors.leftMargin: row.sideMargin + row.depth * Kirigami.Units.gridUnit * 1.5
        anchors.rightMargin: row.sideMargin
        anchors.topMargin: row.verticalPadding
        height: childrenRect.height
    }
}
