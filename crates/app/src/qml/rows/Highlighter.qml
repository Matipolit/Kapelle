import QtQuick
import org.kde.kirigami as Kirigami
import org.kde.syntaxhighlighting

// KSyntaxHighlighting, what Kate highlights with, on a text edit. The
// language is a code fence's (`rust`, `py`, `sh`) or, for a file, found by
// its name.
SyntaxHighlighter {
    id: highlighter

    // A fence's language; empty for none.
    property string lang: ""
    // A file's name, when it is a file that is shown.
    property string fileName: ""

    // Fence names KSyntaxHighlighting knows neither as a language's name
    // nor as a file's ending.
    readonly property var aliases: ({
        "shell": "Bash",
        "console": "Bash",
        "shellsession": "Bash",
        "terminal": "Bash"
    })
    readonly property bool dark: Kirigami.ColorUtils.brightnessForColor(Kirigami.Theme.backgroundColor) === Kirigami.ColorUtils.Dark

    function find() {
        if (fileName !== "")
            return Repository.definitionForFileName(fileName)
        if (lang === "")
            return Repository.definitionForName("None")
        const named = Repository.definitionForName(aliases[lang] ?? lang)
        // What it doesn't know is called "None".
        return named.name !== "None" ? named : Repository.definitionForFileName("x." + lang)
    }

    definition: find()
    theme: Repository.defaultTheme(dark ? Repository.DarkTheme : Repository.LightTheme)
}
