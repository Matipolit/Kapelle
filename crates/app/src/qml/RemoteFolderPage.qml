import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import org.kde.kirigamiaddons.delegates as Delegates
import kapelle

// A folder on another machine, for a project there, from the folders that
// machine lists: its home first, a path can be typed, and a folder opens on
// a click. "Add this folder" adds the one shown and goes back.
Kirigami.ScrollablePage {
    id: page

    required property var session
    // The machine's name.
    required property string machine

    // The session has one folder list, for the last asked: this page's
    // only while it is of this page's machine. Another page over this one
    // may have asked another machine since; this one asks again when it is
    // back on top.
    readonly property var folders: session.folders
    readonly property bool ours: folders.machine === page.machine
    readonly property bool waiting: ours && folders.waiting
    // The folder shown, as the machine names it; empty while it is asked
    // and when it couldn't be listed.
    readonly property string shown: ours ? folders.path : ""
    // The last folder this page showed, to list again when it is back.
    property string at: ""
    // Something was typed into the path since the last asking: an answer
    // doesn't write over it.
    property bool typing: false
    // Up from what the path field says, which is the folder shown unless
    // something else was typed.
    readonly property string typed: pathField.text.trim()
    readonly property string up: Backend.parentFolder(typed)

    function list(path) {
        page.typing = false
        Backend.listFolders(page.machine, path)
    }
    function open(name) {
        page.list((shown.endsWith("/") ? shown : shown + "/") + name)
    }
    function add() {
        Backend.addProjectOn(page.folders.machine, page.shown)
        applicationWindow().pageStack.layers.pop()
    }

    title: "Add a project on " + machine

    // Opened, or back on top: home the first time, then where it was.
    QQC2.StackView.onActivated: {
        page.list(page.at)
        pathField.forceActiveFocus()
    }

    // Each answer: its path as the machine has it, to go on from.
    onShownChanged: {
        if (shown === "")
            return
        page.at = shown
        if (!page.typing)
            pathField.text = shown
    }

    // Only while this page is the top layer.
    Shortcut {
        sequences: [StandardKey.Cancel]
        enabled: applicationWindow()?.pageStack.layers.currentItem === page
        onActivated: applicationWindow().pageStack.layers.pop()
    }

    header: QQC2.ToolBar {
        contentItem: ColumnLayout {
            spacing: Kirigami.Units.smallSpacing

            RowLayout {
                spacing: Kirigami.Units.smallSpacing

                QQC2.TextField {
                    id: pathField

                    Layout.fillWidth: true
                    cursorDelegate: TextCursor {}
                    placeholderText: "A folder on " + page.machine + ": /home/me/project or ~/project"
                    onTextEdited: page.typing = true
                    onAccepted: page.list(page.typed)
                }

                QQC2.ToolButton {
                    text: "Home"
                    icon.name: "go-home"
                    onClicked: page.list("")
                }

                QQC2.ToolButton {
                    text: "Up"
                    icon.name: "go-up"
                    enabled: page.up !== page.typed
                    onClicked: page.list(page.up)
                }
            }

            Kirigami.InlineMessage {
                Layout.fillWidth: true
                type: Kirigami.MessageType.Error
                text: page.ours ? page.folders.problem : ""
                visible: text !== ""
            }
        }
    }

    ListView {
        id: folderList

        model: page.ours && !page.waiting ? page.folders.folders : []
        reuseItems: false

        Kirigami.LoadingPlaceholder {
            anchors.centerIn: parent
            visible: page.waiting
            text: "Asking " + page.machine + "…"
        }

        Kirigami.PlaceholderMessage {
            anchors.centerIn: parent
            width: parent.width - Kirigami.Units.gridUnit * 4
            visible: !page.waiting && page.shown !== "" && folderList.count === 0
            text: "No folders here"
        }

        delegate: Delegates.RoundedItemDelegate {
            id: folderRow

            required property string modelData

            width: ListView.view.width
            // A list to scan: as high as its text and a little around it,
            // not the two grid units of the delegate.
            implicitHeight: implicitContentHeight + topPadding + bottomPadding
            verticalPadding: Kirigami.Units.smallSpacing + 1
            highlighted: false
            onClicked: page.open(modelData)

            contentItem: RowLayout {
                spacing: Kirigami.Units.smallSpacing

                Kirigami.Icon {
                    source: "folder"
                    implicitWidth: Kirigami.Units.iconSizes.small
                    implicitHeight: Kirigami.Units.iconSizes.small
                }

                QQC2.Label {
                    textFormat: Text.PlainText
                    Layout.fillWidth: true
                    text: folderRow.modelData
                    elide: Text.ElideRight
                }
            }
        }
    }

    footer: QQC2.ToolBar {
        position: QQC2.ToolBar.Footer

        contentItem: RowLayout {
            spacing: Kirigami.Units.smallSpacing

            Item {
                Layout.fillWidth: true
            }

            QQC2.Button {
                text: "Add this folder"
                icon.name: "folder-new"
                enabled: !page.waiting && page.shown !== ""
                onClicked: page.add()
            }
        }
    }
}
