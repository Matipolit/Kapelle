// What draws the composer's Markdown as it will look: a QSyntaxHighlighter
// on the text area's document, styled by kapelle_core::composer_style (see
// composer_style.rs). Markdown's own symbols take no room off the cursor's
// line: their letter spacing is minus their width.
#pragma once

#include <QColor>
#include <QFont>
#include <QHash>
#include <QList>
#include <QPointer>
#include <QQuickTextDocument>
#include <QString>
#include <QSyntaxHighlighter>
#include <QTextCharFormat>

namespace kapelle {

// The bits of kapelle_core::composer_style's flags.
namespace style {
const quint16 strong = 1 << 0;
const quint16 emphasis = 1 << 1;
const quint16 strike = 1 << 2;
const quint16 code = 1 << 3;
const quint16 link = 1 << 4;
const quint16 code_block = 1 << 5;
const quint16 symbol = 1 << 6;
const quint16 block_symbol = 1 << 7;
const int heading_shift = 8;
const quint16 heading_mask = 0b111 << heading_shift;
} // namespace style

class ComposerStyle : public QSyntaxHighlighter
{
    Q_OBJECT
    Q_PROPERTY(QQuickTextDocument *document READ quickDocument WRITE setQuickDocument)
    Q_PROPERTY(int cursorPosition READ cursorPosition WRITE setCursorPosition)
    Q_PROPERTY(QFont font READ font WRITE setFont)
    Q_PROPERTY(QColor symbolColor READ symbolColor WRITE setSymbolColor)
    Q_PROPERTY(QColor linkColor READ linkColor WRITE setLinkColor)
    Q_PROPERTY(QColor codeBackground READ codeBackground WRITE setCodeBackground)
    Q_PROPERTY(QString codeFamily READ codeFamily WRITE setCodeFamily)

public:
    explicit ComposerStyle(QObject *parent = nullptr);
    ~ComposerStyle() override;

    QQuickTextDocument *quickDocument() const { return m_quickDocument; }
    void setQuickDocument(QQuickTextDocument *document);
    // Styles `document` from now on; none for null.
    void attach(QTextDocument *document);
    int cursorPosition() const { return m_cursorPosition; }
    // -1 shows no line's symbols.
    void setCursorPosition(int position);
    // The text area's font, for knowing when it changes: what is measured
    // is the document's.
    QFont font() const { return m_font; }
    void setFont(const QFont &font);
    QColor symbolColor() const { return m_symbolColor; }
    void setSymbolColor(const QColor &color);
    QColor linkColor() const { return m_linkColor; }
    void setLinkColor(const QColor &color);
    QColor codeBackground() const { return m_codeBackground; }
    void setCodeBackground(const QColor &color);
    QString codeFamily() const { return m_codeFamily; }
    void setCodeFamily(const QString &family);
    // The time spent styling since it was last taken, for the typing probe
    // (KAPELLE_TYPING_PROBE); only counted while that runs.
    qint64 takeStylingNanos();

protected:
    void highlightBlock(const QString &text) override;

private:
    struct Run {
        int start;
        int end;
        quint16 flags;
    };

    // Reads the whole text again. Connected before the base class's own
    // restyling of what was edited, so that it styles with this.
    void parse(int position, int removed, int added);
    // Restyles the other lines whose styling the edit changed (a fence
    // opened above them). Connected after the base class.
    void restyleChanged(int position, int removed, int added);
    void restyleAll();
    // The runs on `block`, by where they are in it, hashed.
    size_t hashOf(const QTextBlock &block) const;
    QList<Run>::const_iterator firstRunIn(const QTextBlock &block) const;
    QFont fontFor(quint16 flags) const;
    QTextCharFormat format(quint16 flags, bool revealed);
    QTextCharFormat hidden(quint16 flags, const QString &character);

    QPointer<QQuickTextDocument> m_quickDocument;
    QList<Run> m_runs;
    int m_cursorPosition = -1;
    // The cursor's line: its paragraph (block), and which of the lines that
    // Shift+Enter's separators (U+2028) make in it.
    int m_cursorBlock = -1;
    int m_cursorSegment = 0;
    // Our own restyling is going on: the document's change signals are ours.
    bool m_restyling = false;
    QFont m_font;
    QColor m_symbolColor = QColor(128, 128, 128);
    QColor m_linkColor = QColor(41, 128, 185);
    QColor m_codeBackground = QColor(127, 127, 127, 30);
    QString m_codeFamily = QStringLiteral("monospace");
    QHash<quint32, QTextCharFormat> m_formats;
    QHash<QPair<quint16, QString>, QTextCharFormat> m_hidden;
    qint64 m_stylingNanos = 0;
};

} // namespace kapelle
