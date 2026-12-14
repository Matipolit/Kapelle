// Run with tools/qml-tests.sh.
import QtQuick
import QtTest
import org.kde.kirigami as Kirigami
import "../../src/qml/rows" as Rows

Item {
    width: 600
    height: 300

    Rows.AttachedRow {
        id: row

        width: 600
        index: 0
        row_id: "i:f"
        item: "i"
        kind: "attached"
        depth: 1
        text: ""
        lang: ""
        title: ""
        status: ""
        tool: ""
        openable: false
        open: false
        streaming: false
        extra: ({
            stripe: "user",
            files: [
                { name: "a b.txt", size: "5 B", path: "/d/attached/t/a b.txt" },
                { name: "50% #1.csv", size: "2.0 KB", path: "/d/attached/t/50% #1.csv" },
            ],
        })
    }

    TestCase {
        name: "AttachedRow"
        when: windowShown

        // The chips the row shows, in order.
        function chips() {
            const found = []
            const walk = item => {
                for (const child of item.children) {
                    if (child instanceof Kirigami.Chip)
                        found.push(child)
                    walk(child)
                }
            }
            walk(row)
            return found
        }

        function test_a_chip_for_each_file() {
            tryVerify(() => chips().length === 2)
            compare(chips().map(chip => chip.text), ["a b.txt · 5 B", "50% #1.csv · 2.0 KB"])
            // Not to be taken out of a message that went.
            verify(!chips()[0].closable)
            verify(row.height > 0)
        }

        function test_paths_open_as_escaped_urls() {
            compare(row.fileUrl("/d/attached/t/a b.txt"), "file:///d/attached/t/a%20b.txt")
            compare(row.fileUrl("/d/attached/t/50% #1.csv"), "file:///d/attached/t/50%25%20%231.csv")
        }
    }
}
