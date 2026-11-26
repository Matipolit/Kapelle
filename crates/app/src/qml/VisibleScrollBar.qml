import QtQuick
import QtQuick.Controls as QQC2
import org.kde.kirigami as Kirigami

// A scroll bar that is always there and stands out from the page, for the
// long views (the chat, the reader). Breeze's hides until the pointer is
// over it, and its handle is barely darker than the background.
QQC2.ScrollBar {
    id: bar

    policy: QQC2.ScrollBar.AlwaysOn
    // Only while there is something to scroll.
    visible: size < 1
    // A long thread still has a handle big enough to take hold of.
    minimumSize: 0.05
    padding: 2

    contentItem: Rectangle {
        implicitWidth: bar.vertical ? Kirigami.Units.smallSpacing * 2 : 0
        implicitHeight: bar.vertical ? 0 : Kirigami.Units.smallSpacing * 2
        radius: Math.min(width, height) / 2
        color: Kirigami.Theme.textColor
        opacity: bar.pressed ? 0.7 : bar.hovered ? 0.5 : 0.3

        Behavior on opacity {
            NumberAnimation {
                duration: Kirigami.Units.shortDuration
            }
        }
    }

    // The track, faint, so the handle's place along it reads at a glance.
    background: Rectangle {
        color: Kirigami.Theme.textColor
        opacity: 0.06
        radius: Math.min(width, height) / 2
    }
}
