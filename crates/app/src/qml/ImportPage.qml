import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import Qt.labs.qmlmodels
import org.kde.kirigami as Kirigami
import org.kde.kirigamiaddons.delegates as Delegates
import kapelle

// T3 Code's chats, grouped by T3 project, to tick the ones to bring into
// Kapelle. Nothing is ticked when it opens; chats imported before are
// greyed and can't be ticked. The import runs in the service, a chat at a
// time; the page shows how far it is and, at the end, how it went.
Kirigami.ScrollablePage {
    id: page

    required property var session

    readonly property var chats: session.t3Chats
    readonly property bool importing: session.t3Importing
    // The chats ticked, by id: `{id: true}`. Replaced, never changed in
    // place, so that what depends on it follows.
    property var ticked: ({})
    // The groups folded, by project title, the same way.
    property var folded: ({})
    property string filter: ""

    // The chats the filter lets through: each word in the chat's or its
    // project's title, as the sidebar filters threads.
    readonly property var shown: {
        const words = filter.toLowerCase().split(/\s+/).filter(word => word !== "")
        return (chats ?? []).filter(chat => {
            const text = (chat.title + " " + chat.projectTitle).toLowerCase()
            return words.every(word => text.includes(word))
        })
    }
    // The groups shown, by T3 project title, the one with the newest chat
    // first (the chats come newest first); each with its chats in order.
    readonly property var groups: {
        const byTitle = {}
        const order = []
        for (const chat of shown) {
            if (!(chat.projectTitle in byTitle)) {
                byTitle[chat.projectTitle] = { title: chat.projectTitle, root: chat.scratch ? "" : chat.projectRoot, scratch: chat.scratch, chats: [] }
                order.push(byTitle[chat.projectTitle])
            }
            byTitle[chat.projectTitle].chats.push(chat)
        }
        return order
    }
    // The list's rows: a group's header, then its chats unless it is
    // folded (never while filtering).
    readonly property var rows: {
        const rows = []
        for (const group of groups) {
            const open = filter.trim() !== "" || !folded[group.title]
            rows.push({ kind: "group", key: "group:" + group.title, group: group, open: open })
            if (open) {
                for (const chat of group.chats)
                    rows.push({ kind: "chat", key: chat.id, chat: chat })
            }
        }
        return rows
    }
    // The ids ticked, newest first, of chats there are to import.
    readonly property var tickedIds: (chats ?? []).filter(chat => !chat.imported && ticked[chat.id]).map(chat => chat.id)

    function count(n) {
        return n === 1 ? "1 chat" : n + " chats"
    }
    function importable(list) {
        return list.filter(chat => !chat.imported)
    }
    // Ticks or unticks each of `list` that can be imported.
    function tick(list, on) {
        const now = Object.assign({}, ticked)
        for (const chat of importable(list)) {
            if (on)
                now[chat.id] = true
            else
                delete now[chat.id]
        }
        ticked = now
    }
    function toggleFold(title) {
        const now = Object.assign({}, folded)
        if (now[title])
            delete now[title]
        else
            now[title] = true
        folded = now
    }
    // A chat's last activity: the day, and the year when it isn't this one.
    function day(ms) {
        const at = new Date(Number(ms))
        return Qt.formatDate(at, at.getFullYear() === new Date().getFullYear() ? "d MMM" : "d MMM yyyy")
    }
    function close() {
        if (!page.importing)
            applicationWindow().pageStack.layers.pop()
    }

    title: "Import from T3 Code"

    Component.onCompleted: Backend.listT3Chats()

    // Only while this page is the top layer: Esc closes what is in front.
    Shortcut {
        sequences: [StandardKey.Cancel]
        enabled: applicationWindow()?.pageStack.layers.currentItem === page
        onActivated: page.close()
    }

    header: QQC2.ToolBar {
        visible: page.session.t3Problem === ""

        contentItem: RowLayout {
            spacing: Kirigami.Units.smallSpacing

            Kirigami.SearchField {
                id: search

                Layout.fillWidth: true
                Layout.maximumWidth: Kirigami.Units.gridUnit * 20
                placeholderText: "Filter chats…"
                // Filter as typed, not on Enter.
                autoAccept: false
                onTextChanged: page.filter = text
            }

            Item {
                Layout.fillWidth: true
            }

            QQC2.ToolButton {
                text: "Select all"
                enabled: !page.importing && page.importable(page.shown).length > 0
                onClicked: page.tick(page.shown, true)
            }

            QQC2.ToolButton {
                text: "Select none"
                enabled: !page.importing && page.tickedIds.length > 0
                onClicked: page.tick(page.shown, false)
            }
        }
    }

    ListView {
        id: list

        model: page.rows
        reuseItems: false

        Kirigami.PlaceholderMessage {
            anchors.centerIn: parent
            width: parent.width - Kirigami.Units.gridUnit * 4
            visible: page.session.t3Problem !== ""
            icon.name: "dialog-warning"
            text: "T3 Code's chats can't be read"
            explanation: page.session.t3Problem
        }

        Kirigami.PlaceholderMessage {
            anchors.centerIn: parent
            width: parent.width - Kirigami.Units.gridUnit * 4
            visible: page.session.t3Problem === "" && page.chats !== null && page.chats !== undefined && list.count === 0
            text: page.filter.trim() !== "" ? "No chats match" : "T3 Code has no chats"
        }

        Kirigami.LoadingPlaceholder {
            anchors.centerIn: parent
            visible: page.session.t3Problem === "" && (page.chats === null || page.chats === undefined)
        }

        delegate: DelegateChooser {
            role: "kind"

            // A T3 project: its box ticks all its chats that can be
            // imported, and shows mixed when some are ticked.
            DelegateChoice {
                roleValue: "group"

                Delegates.RoundedItemDelegate {
                    id: groupRow

                    required property var modelData

                    readonly property var group: modelData.group
                    readonly property var choosable: page.importable(group.chats)
                    readonly property int tickedHere: choosable.filter(chat => page.ticked[chat.id]).length

                    width: ListView.view.width
                    // A list to scan: as high as what is in it and a little
                    // around it, not the two grid units of the delegate.
                    implicitHeight: implicitContentHeight + topPadding + bottomPadding
                    verticalPadding: Kirigami.Units.smallSpacing
                    highlighted: false
                    onClicked: page.toggleFold(group.title)

                    contentItem: RowLayout {
                        spacing: Kirigami.Units.smallSpacing

                        Kirigami.Icon {
                            source: groupRow.modelData.open ? "arrow-down" : "arrow-right"
                            implicitWidth: Kirigami.Units.iconSizes.small
                            implicitHeight: Kirigami.Units.iconSizes.small
                        }

                        QQC2.CheckBox {
                            // Set from the ticks, never by its own clicking:
                            // a click leaves it as it is, and ticks the chats.
                            // (Not `checkable: false`: the style draws no box
                            // for one that can't be checked.)
                            nextCheckState: () => checkState
                            tristate: true
                            enabled: !page.importing && groupRow.choosable.length > 0
                            checkState: groupRow.tickedHere === 0 ? Qt.Unchecked : groupRow.tickedHere === groupRow.choosable.length ? Qt.Checked : Qt.PartiallyChecked
                            onClicked: page.tick(groupRow.group.chats, groupRow.tickedHere < groupRow.choosable.length)

                            QQC2.ToolTip.text: groupRow.tickedHere < groupRow.choosable.length ? "Tick this project's chats" : "Untick this project's chats"
                            QQC2.ToolTip.visible: hovered && enabled
                            QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay
                        }

                        QQC2.Label {
                            textFormat: Text.PlainText
                            text: groupRow.group.title
                            font.bold: true
                            elide: Text.ElideRight
                            Layout.maximumWidth: groupRow.width / 3
                        }

                        QQC2.Label {
                            textFormat: Text.PlainText
                            Layout.fillWidth: true
                            text: groupRow.group.scratch ? "→ Scratch" : groupRow.group.root
                            color: Kirigami.Theme.disabledTextColor
                            elide: Text.ElideMiddle
                        }

                        QQC2.Label {
                            textFormat: Text.PlainText
                            text: groupRow.tickedHere + "/" + groupRow.choosable.length
                            color: Kirigami.Theme.disabledTextColor
                            font.features: { "tnum": 1 }
                        }
                    }
                }
            }

            // A chat: ticked or not; greyed when imported before.
            DelegateChoice {
                roleValue: "chat"

                Delegates.RoundedItemDelegate {
                    id: chatRow

                    required property var modelData

                    readonly property var chat: modelData.chat
                    readonly property bool isTicked: !chat.imported && page.ticked[chat.id] === true

                    width: ListView.view.width
                    implicitHeight: implicitContentHeight + topPadding + bottomPadding
                    verticalPadding: Kirigami.Units.smallSpacing
                    leftPadding: Kirigami.Units.gridUnit * 1.5
                    highlighted: false
                    enabled: !chat.imported && !page.importing
                    onClicked: page.tick([chat], !isTicked)

                    contentItem: RowLayout {
                        spacing: Kirigami.Units.smallSpacing

                        QQC2.CheckBox {
                            // As the project's: the ticks set it.
                            nextCheckState: () => checkState
                            checked: chatRow.isTicked
                            onClicked: page.tick([chatRow.chat], !chatRow.isTicked)
                        }

                        QQC2.Label {
                            textFormat: Text.PlainText
                            Layout.fillWidth: true
                            text: chatRow.chat.title
                            elide: Text.ElideRight
                        }

                        QQC2.Label {
                            visible: chatRow.chat.imported
                            text: "imported"
                            color: Kirigami.Theme.disabledTextColor
                            font.italic: true
                        }

                        QQC2.Label {
                            textFormat: Text.PlainText
                            text: chatRow.chat.provider === "codex" ? "Codex · read only for now" : "Claude"
                            color: Kirigami.Theme.disabledTextColor
                        }

                        QQC2.Label {
                            textFormat: Text.PlainText
                            Layout.minimumWidth: Kirigami.Units.gridUnit * 4
                            horizontalAlignment: Text.AlignRight
                            text: page.day(chatRow.chat.lastActivityAt)
                            color: Kirigami.Theme.disabledTextColor
                        }

                        // How long the chat is, with what the number counts.
                        QQC2.Label {
                            textFormat: Text.PlainText
                            Layout.minimumWidth: Kirigami.Units.gridUnit * 4.5
                            horizontalAlignment: Text.AlignRight
                            text: chatRow.chat.items === 1 ? "1 item" : chatRow.chat.items + " items"
                            color: Kirigami.Theme.disabledTextColor
                            font.features: { "tnum": 1 }
                        }
                    }
                }
            }
        }
    }

    footer: QQC2.ToolBar {
        visible: page.session.t3Problem === "" || page.session.t3Done !== ""
        position: QQC2.ToolBar.Footer

        contentItem: ColumnLayout {
            spacing: Kirigami.Units.smallSpacing

            // How it went: the count, then the chats that didn't come in.
            Kirigami.InlineMessage {
                Layout.fillWidth: true
                visible: page.session.t3Done !== ""
                type: failures.text !== "" ? Kirigami.MessageType.Warning : Kirigami.MessageType.Positive
                text: page.session.t3Done.split("\n")[0]
                actions: [
                    Kirigami.Action {
                        text: "OK"
                        icon.name: "dialog-ok"
                        onTriggered: page.close()
                    }
                ]
            }

            QQC2.Label {
                id: failures

                Layout.fillWidth: true
                visible: text !== ""
                textFormat: Text.PlainText
                text: page.session.t3Done.split("\n").slice(1).join("\n")
                wrapMode: Text.Wrap
            }

            RowLayout {
                spacing: Kirigami.Units.smallSpacing

                Spinner {
                    visible: page.importing
                }

                QQC2.Label {
                    textFormat: Text.PlainText
                    Layout.fillWidth: true
                    horizontalAlignment: page.importing ? Text.AlignLeft : Text.AlignRight
                    text: page.importing ? page.session.t3Progress : page.count(page.tickedIds.length)
                    color: page.importing ? Kirigami.Theme.textColor : Kirigami.Theme.disabledTextColor
                }

                QQC2.Button {
                    text: "Cancel"
                    icon.name: "dialog-cancel"
                    enabled: !page.importing
                    onClicked: page.close()
                }

                QQC2.Button {
                    text: "Import"
                    icon.name: "document-import"
                    enabled: !page.importing && page.tickedIds.length > 0
                    onClicked: Backend.importT3Chats(page.tickedIds)
                }
            }
        }
    }
}
