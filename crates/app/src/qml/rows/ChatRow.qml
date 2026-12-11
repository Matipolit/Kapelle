import QtQuick
import org.kde.kirigami as Kirigami
import kapelle

// What every row of the chat is: as wide as the list, set in by its depth,
// with the model's roles as properties. A row of a message has a stripe
// down its left side, the user's quiet, the agent's in the accent colour;
// a row of the agent's work sits on a sunken panel, its text a step
// smaller and dimmer (see `kapelle_core::view` for which rows are which).
Item {
    id: row

    required property int index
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

    // One selection over the list's rows (ChatSelection), and the text in
    // this row that it takes in; null for none.
    property var selection: null
    property TextEdit selectable: null

    // The row's content goes here.
    default property alias content: body.data
    property real verticalPadding: Kirigami.Units.smallSpacing
    // The room left and right of the content.
    property real sideMargin: Kirigami.Units.largeSpacing * 2
    // Where the stripe starts: below the gap a message begins with.
    property real stripeTop: 0

    // `user`, `agent` or empty; where the row is in a panel, or empty.
    readonly property string stripe: extra && extra.stripe ? extra.stripe : ""
    readonly property string panel: extra && extra.panel ? extra.panel : ""
    readonly property bool inPanel: panel !== ""
    readonly property bool panelTop: panel === "top" || panel === "only"
    readonly property bool panelBottom: panel === "bottom" || panel === "only"
    // The reader's rows belong to no message: no room for a stripe.
    readonly property bool inChat: item !== ""
    readonly property real stripeWidth: 3
    readonly property real panelPadding: Kirigami.Units.largeSpacing
    // Where every chat row's content starts, stripe or not.
    readonly property real contentLeft: sideMargin + (inChat ? stripeWidth + Kirigami.Units.largeSpacing * 1.5 : 0)

    // The chat's text size (Settings), a step smaller in a panel.
    readonly property real pointSize: Backend.session.textSize > 0 ? Backend.session.textSize : Kirigami.Theme.defaultFont.pointSize
    readonly property real rowPointSize: inPanel ? pointSize * 0.9 : pointSize
    readonly property font textFont: Qt.font({ family: Kirigami.Theme.defaultFont.family, pointSize: rowPointSize, italic: inPanel })
    readonly property font plainFont: Qt.font({ family: Kirigami.Theme.defaultFont.family, pointSize: rowPointSize })
    readonly property font smallFont: Qt.font({ family: Kirigami.Theme.defaultFont.family, pointSize: rowPointSize * 0.85 })
    // The system's fixed-width font, for code and commands: a step smaller
    // than the text beside it, as fixed-width letters are larger at one
    // size, and a line with both would be higher than its neighbours.
    readonly property real fixedScale: 0.9
    readonly property font fixedFont: Qt.font({ family: "monospace", pointSize: rowPointSize * fixedScale })
    readonly property color textColor: inPanel ? Kirigami.Theme.disabledTextColor : Kirigami.Theme.textColor

    width: ListView.view ? ListView.view.width : 0

    // Shows its part of the selection: when it is made, and when the
    // selection, its place in the list or its text changes.
    function showSelection() {
        if (selection)
            selection.show(row)
    }
    Component.onCompleted: showSelection()
    onIndexChanged: showSelection()
    Connections {
        target: row.selection
        function onUpdated() {
            row.showSelection()
        }
    }
    Connections {
        target: row.selection ? row.selectable : null
        function onTextChanged() {
            row.showSelection()
        }
    }
    implicitHeight: body.childrenRect.height + verticalPadding * 2 + (panelTop ? panelPadding : 0) + (panelBottom ? panelPadding : 0)

    // The panel the agent's work sits on: as wide as the message's text
    // and its framed blocks (code, a question), so a message has one left
    // edge and one right edge.
    Rectangle {
        visible: row.inPanel
        x: row.contentLeft
        y: row.panelTop ? Kirigami.Units.smallSpacing : 0
        width: row.width - x - row.sideMargin
        height: row.height - y - (row.panelBottom ? Kirigami.Units.smallSpacing : 0)
        color: Kirigami.Theme.alternateBackgroundColor
        topLeftRadius: row.panelTop ? Kirigami.Units.cornerRadius : 0
        topRightRadius: row.panelTop ? Kirigami.Units.cornerRadius : 0
        bottomLeftRadius: row.panelBottom ? Kirigami.Units.cornerRadius : 0
        bottomRightRadius: row.panelBottom ? Kirigami.Units.cornerRadius : 0
    }

    // Whose message it is.
    Rectangle {
        visible: row.stripe !== ""
        x: row.sideMargin
        y: row.stripeTop
        width: row.stripeWidth
        height: row.height - y
        color: row.stripe === "agent" ? Kirigami.Theme.highlightColor : Kirigami.Theme.disabledTextColor
        opacity: row.stripe === "agent" ? 1 : 0.6
    }

    Item {
        id: body

        anchors.left: parent.left
        anchors.right: parent.right
        anchors.top: parent.top
        anchors.leftMargin: row.contentLeft + (row.inPanel ? row.panelPadding : 0) + row.depth * Kirigami.Units.gridUnit * 1.5
        anchors.rightMargin: row.sideMargin + (row.inPanel ? row.panelPadding : 0)
        anchors.topMargin: row.verticalPadding + (row.panelTop ? row.panelPadding : 0)
        height: childrenRect.height
    }
}
