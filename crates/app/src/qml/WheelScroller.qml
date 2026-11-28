import QtQuick
import org.kde.kirigami as Kirigami

// Scrolls a Flickable with the mouse wheel, smoothly like Kirigami does but
// keeping up with a fast wheel.
//
// Kirigami's WheelHandler, which Breeze's ScrollView puts on what it holds,
// starts its animation over from where the view is at every wheel event. A
// high-resolution wheel turned fast sends events faster than frames are
// drawn, so the view stays put until the wheel slows down. Here a wheel event
// only moves where the view is headed, and every frame takes the view a part
// of the rest of the way.
//
// For a Flickable that isn't in a QQC2.ScrollView (that one would scroll it
// too); give it its scroll bars with `QQC2.ScrollBar.vertical` and
// `.horizontal`.
Kirigami.WheelHandler {
    id: handler

    // With it, Ctrl and the wheel zoom instead of scrolling by pages: `zoomed`
    // says by how many notches (up is in) and where, in the view.
    property bool zooms: false

    signal zoomed(real notches, point at)

    // Wheel events come to `onWheel` and are scrolled here, not by Kirigami.
    scrollFlickableTarget: false

    // The two directions, each with where the view is headed (`goal`, not
    // rounded to a pixel: a wheel turned slowly takes the next step from
    // there, so that rounding each step doesn't add up) and where we last put
    // the view (`placed`: if it is elsewhere, something else moved it, and
    // that wins).
    readonly property var axes: [
        { at: "contentX", origin: "originX", length: "contentWidth", before: "leftMargin", after: "rightMargin", size: "width", goal: 0, placed: 0 },
        { at: "contentY", origin: "originY", length: "contentHeight", before: "topMargin", after: "bottomMargin", size: "height", goal: 0, placed: 0 },
    ]

    // The first and last places for the view along `axis`. A ListView of rows
    // of many heights keeps re-estimating them, so they are asked for anew.
    function bounds(axis) {
        const view = target as Flickable
        const first = view[axis.origin] - view[axis.before]
        return [first, Math.max(first, view[axis.origin] + view[axis.length] + view[axis.after] - view[axis.size])]
    }

    function place(axis, at) {
        axis.placed = at
        target[axis.at] = at
    }

    // `at` on the screen's pixels, so that text isn't left cut through.
    function aligned(at) {
        const ratio = target.Screen.devicePixelRatio || 1
        return Math.round(at * ratio) / ratio
    }

    // Sends the view along `axis` by `change` (positive is back, to the
    // start, as the wheel's deltas are).
    function scroll(axis, change) {
        const view = target as Flickable
        const [first, last] = bounds(axis)
        if (change === 0 || last <= first)
            return
        const from = frames.running || Math.abs(view[axis.at] - axis.placed) <= 1 ? axis.goal : view[axis.at]
        axis.goal = Math.max(first, Math.min(last, from - change))
        if (!Kirigami.Settings.smoothScroll || Kirigami.Units.longDuration <= 0) {
            place(axis, aligned(axis.goal))
        } else if (!frames.running) {
            for (const each of axes)
                each.placed = view[each.at]
            frames.start()
        }
    }

    onWheel: wheel => {
        wheel.accepted = true
        if (!target)
            return
        if (zooms && (wheel.modifiers & Qt.ControlModifier)) {
            // A touchpad has no notches: about a notch to every 120 pixels.
            const notches = wheel.angleDelta.y !== 0 ? wheel.angleDelta.y / 120 : wheel.pixelDelta.y / 120
            if (notches !== 0)
                zoomed(notches, Qt.point(wheel.x, wheel.y))
            return
        }
        let angle = wheel.angleDelta
        let pixels = wheel.pixelDelta
        if (wheel.modifiers & Qt.AltModifier) {
            angle = Qt.point(angle.y, angle.x)
            pixels = Qt.point(pixels.y, pixels.x)
        }
        const page = wheel.modifiers & (Qt.ControlModifier | Qt.ShiftModifier)
        const change = (notches, pixels, step, size) => page ? Math.max(-1, Math.min(1, notches)) * size
                                                             : notches !== 0 ? notches * step : pixels
        const view = target as Flickable
        scroll(axes[0], change(angle.x / 120, pixels.x, horizontalStepSize, view.width - view.leftMargin - view.rightMargin))
        scroll(axes[1], change(angle.y / 120, pixels.y, verticalStepSize, view.height - view.topMargin - view.bottomMargin))
    }

    readonly property FrameAnimation frames: FrameAnimation {
        onTriggered: {
            const view = handler.target
            // Two thirds of the way in a quarter of Kirigami's long
            // duration; a hundredth of the way left in about one.
            const share = 1 - Math.exp(-frameTime * 1000 * 4 / Kirigami.Units.longDuration)
            let moving = false
            for (const axis of handler.axes) {
                if (!view || Math.abs(view[axis.at] - axis.placed) > 1) {
                    stop()
                    return
                }
                const [first, last] = handler.bounds(axis)
                const goal = Math.max(first, Math.min(last, axis.goal))
                const rest = goal - view[axis.at]
                if (Math.abs(rest) < 0.5 || Math.abs(rest * (1 - share)) < 0.5) {
                    if (view[axis.at] !== handler.aligned(goal))
                        handler.place(axis, handler.aligned(goal))
                } else {
                    handler.place(axis, view[axis.at] + rest * share)
                    moving = true
                }
            }
            if (!moving)
                stop()
        }
    }
}
