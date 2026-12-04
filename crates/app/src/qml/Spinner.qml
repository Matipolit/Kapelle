import QtQuick
import org.kde.kirigami as Kirigami

// Something under way: the style's turning gear, but turned in steps, 12 a
// second, in place of QQC2.BusyIndicator.
//
// The style's indicator turns with an animator that never ends, so the
// window is drawn again at every frame of the screen, all of it (Qt Quick
// draws a window whole): 100 times a second on a 100 Hz screen, which took
// 17% of the laptop's GPU in a large window for an icon of 16 pixels. Here a
// timer moves the gear a step at a time, set by the clock so that every
// spinner in the window steps at the same moment and they share one frame.
//
// The gear has 8 teeth, so it looks the same every 45°: a step of 15° is a
// third of a tooth, and a turn still takes 2 s, as the style's does.
Item {
    id: spinner

    // False shows nothing and stops the clock, as BusyIndicator's does.
    property bool running: true

    readonly property int stepMs: 1000 / 12
    readonly property int steps: 24
    property int step: 0

    // As the style's: not while hidden, nor when animations are turned off.
    readonly property bool turning: running && visible && Window.visibility !== Window.Hidden
        && Kirigami.Units.longDuration > 1

    implicitWidth: Kirigami.Units.iconSizes.small
    implicitHeight: Kirigami.Units.iconSizes.small

    function tick() {
        const now = Date.now()
        step = Math.floor(now / stepMs) % steps
        if (turning) {
            // To the next step's moment by the clock, which is the same for
            // every spinner.
            timer.interval = stepMs - now % stepMs
            timer.restart()
        } else {
            timer.stop()
        }
    }

    onTurningChanged: tick()
    Component.onCompleted: tick()

    Timer {
        id: timer
        onTriggered: spinner.tick()
    }

    Kirigami.Icon {
        anchors.centerIn: parent
        width: Math.min(parent.width, parent.height)
        height: width
        visible: spinner.running
        source: "process-working-symbolic"
        smooth: true
        rotation: spinner.step * 360 / spinner.steps
    }
}
