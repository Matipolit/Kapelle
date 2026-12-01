import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

// A code block: its language, a way to copy it, and the code, highlighted
// the way Kate would (see Highlighter.qml).
ChatRow {
    id: row

    // What is selected in it, for the reader.
    readonly property alias selectedText: code.selectedText
    function deselect() {
        code.deselect()
    }

    signal copyRequested(string text)

    selectable: code

    QQC2.Frame {
        width: parent.width
        padding: 0

        contentItem: ColumnLayout {
            spacing: 0

            RowLayout {
                Layout.fillWidth: true
                Layout.leftMargin: Kirigami.Units.largeSpacing
                spacing: Kirigami.Units.smallSpacing

                QQC2.Label {
                    textFormat: Text.PlainText
                    Layout.fillWidth: true
                    text: row.lang !== "" ? row.lang : "text"
                    color: Kirigami.Theme.disabledTextColor
                    font: row.smallFont
                }

                QQC2.ToolButton {
                    icon.name: "edit-copy"
                    text: "Copy"
                    font: row.smallFont
                    onClicked: row.copyRequested(row.text)
                }
            }

            Kirigami.Separator {
                Layout.fillWidth: true
            }

            Flickable {
                id: scroller

                Layout.fillWidth: true
                implicitHeight: code.implicitHeight + (bar.visible ? bar.height : 0)
                contentWidth: code.implicitWidth
                contentHeight: code.implicitHeight
                clip: true
                // Sideways only: up and down belongs to the chat.
                flickableDirection: Flickable.HorizontalFlick
                boundsBehavior: Flickable.StopAtBounds
                interactive: contentWidth > width

                QQC2.ScrollBar.horizontal: QQC2.ScrollBar {
                    id: bar
                    visible: scroller.contentWidth > scroller.width
                }

                TextEdit {
                    id: code

                    // As wide as the frame at least: a selection can start
                    // right of a short line.
                    width: Math.max(implicitWidth, scroller.width)
                    padding: Kirigami.Units.largeSpacing
                    readOnly: true
                    selectByMouse: true
                    textFormat: TextEdit.PlainText
                    wrapMode: TextEdit.NoWrap
                    // Without the last line's end: no empty line under the code.
                    text: row.text.endsWith("\n") ? row.text.slice(0, -1) : row.text
                    color: Kirigami.Theme.textColor
                    selectionColor: Kirigami.Theme.highlightColor
                    selectedTextColor: Kirigami.Theme.highlightedTextColor
                    font: row.fixedFont

                    HoverHandler {
                        cursorShape: Qt.IBeamCursor
                    }
                }
            }
        }

        // If KDE's highlighting isn't installed the code is shown plain.
        Loader {
            source: "Highlighter.qml"
            onLoaded: {
                item.textEdit = code
                item.lang = Qt.binding(() => row.lang)
            }
        }
    }
}
