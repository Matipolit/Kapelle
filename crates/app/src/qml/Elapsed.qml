import QtQuick

// How long ago `since` (ms since the epoch) was, as text: `duration` (`42 s`,
// `14 min`, `3 h 12 min`) and `ago` (`just now`, `14 min ago`). Kept up to
// date only while `active` (while the text is shown), by a single shot set
// for the moment the text next changes: nothing ticks in between.
QtObject {
    id: elapsed

    property real since
    property bool active: false
    readonly property string duration: describe(now - since).duration
    readonly property string ago: describe(now - since).ago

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

    // How long from `ms` until `describe` says something else.
    function nextChange(ms) {
        if (ms < 0)
            return 1000 - ms
        const step = ms < 60000 ? 1000 : 60000
        return step - ms % step
    }

    function refresh() {
        now = Date.now()
        if (active)
            timer.restart()
        else
            timer.stop()
    }

    onActiveChanged: refresh()
    onSinceChanged: refresh()
    Component.onCompleted: refresh()

    property Timer timer: Timer {
        interval: elapsed.nextChange(elapsed.now - elapsed.since)
        onTriggered: elapsed.refresh()
    }
}
