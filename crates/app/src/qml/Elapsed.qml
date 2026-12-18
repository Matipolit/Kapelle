import QtQuick

// How long ago `since` (ms since the epoch) was, as text: `duration` (`42 s`,
// `14 min`, `3 h 12 min`) and `ago` (`just now`, `14 min ago`). Kept up to
// date only while `active` (while the text is shown), by a single shot set
// for the moment the text shown next changes: `ago` if `showsAgo`, else
// `duration`. Nothing ticks in between.
QtObject {
    id: elapsed

    property real since
    property bool active: false
    // `ago` is the text shown, which says `just now` for a whole minute.
    property bool showsAgo: false
    readonly property string duration: described.duration
    readonly property string ago: described.ago
    readonly property var described: describe(now - since)

    // The clock as last read; read again when the text may have changed.
    property real now: Date.now()

    // `ms`: how long. Clocks that disagree can make it negative: 0 s then.
    function describe(ms) {
        const seconds = Math.floor(Math.max(0, ms) / 1000)
        const minutes = Math.floor(seconds / 60)
        const duration = seconds < 60 ? seconds + " s"
            : minutes < 60 ? minutes + " min"
            : Math.floor(minutes / 60) + " h " + minutes % 60 + " min"
        return { duration: duration, ago: seconds < 60 ? "just now" : duration + " ago" }
    }

    // How long from `ms` until the text shown says something else.
    function nextChange(ms) {
        const first = showsAgo ? 60000 : 1000
        if (ms < first)
            return first - ms
        const step = ms < 60000 ? 1000 : 60000
        return step - ms % step
    }

    // Set once made: what is set while it is made (a constant first)
    // changes before its timer, or even `Date`, is there.
    property bool made: false

    function refresh() {
        if (!made)
            return
        now = Date.now()
        if (active)
            timer.restart()
        else
            timer.stop()
    }

    onActiveChanged: refresh()
    onSinceChanged: refresh()
    onShowsAgoChanged: refresh()
    Component.onCompleted: {
        made = true
        refresh()
    }

    property Timer timer: Timer {
        interval: elapsed.nextChange(elapsed.now - elapsed.since)
        onTriggered: elapsed.refresh()
    }
}
