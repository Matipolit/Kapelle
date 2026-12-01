// See composer_style.rs and composer_highlighter.h.

#include "kapelle/src/composer_style.h"
#include "kapelle/src/composer_highlighter.h"
#include "kapelle/src/composer_style.rs.h"

#include <QAbstractTextDocumentLayout>
#include <QFontMetricsF>
#include <QGuiApplication>
#include <QScopedValueRollback>
#include <QTextBlock>
#include <QTextCursor>
#include <QTextDocument>
#include <QTextLayout>
#include <QtQml/qqml.h>

#include <algorithm>

namespace kapelle {

namespace {

// What a line's runs were when it was last styled.
struct LineHash : QTextBlockUserData {
    size_t hash = 0;
};

// How much larger a heading of each level is.
qreal heading_scale(int level)
{
    switch (level) {
    case 1:
        return 1.5;
    case 2:
        return 1.3;
    case 3:
        return 1.15;
    default:
        return 1.0;
    }
}

const quint16 font_bits = style::strong | style::emphasis | style::code | style::code_block | style::heading_mask;

} // namespace

ComposerStyle::ComposerStyle(QObject *parent)
    : QSyntaxHighlighter(parent)
{
}

ComposerStyle::~ComposerStyle()
{
    // The base class clears its formats on the way out, which the document
    // signals: not to this, half gone by then.
    if (document())
        disconnect(document(), &QTextDocument::contentsChange, this, nullptr);
}

void ComposerStyle::setQuickDocument(QQuickTextDocument *document)
{
    m_quickDocument = document;
    attach(document ? document->textDocument() : nullptr);
}

void ComposerStyle::attach(QTextDocument *document)
{
    if (this->document())
        disconnect(this->document(), &QTextDocument::contentsChange, this, nullptr);
    m_runs.clear();
    if (document)
        connect(document, &QTextDocument::contentsChange, this, &ComposerStyle::parse);
    setDocument(document);
    if (!document)
        return;
    connect(document, &QTextDocument::contentsChange, this, &ComposerStyle::restyleChanged);
    parse(0, 0, 1);
    m_cursorLine = -1;
    setCursorPosition(m_cursorPosition);
    restyleAll();
}

void ComposerStyle::setCursorPosition(int position)
{
    m_cursorPosition = position;
    QTextDocument *document = this->document();
    if (!document)
        return;
    int line = -1;
    if (position >= 0) {
        const QTextBlock block = document->findBlock(position);
        line = block.isValid() ? block.blockNumber() : document->lastBlock().blockNumber();
    }
    if (line == m_cursorLine)
        return;
    const QTextBlock left = document->findBlockByNumber(m_cursorLine);
    m_cursorLine = line;
    QScopedValueRollback<bool> restyling(m_restyling, true);
    if (left.isValid())
        rehighlightBlock(left);
    if (const QTextBlock entered = document->findBlockByNumber(line); entered.isValid())
        rehighlightBlock(entered);
}

void ComposerStyle::setFont(const QFont &font)
{
    m_font = font;
    restyleAll();
}

void ComposerStyle::setSymbolColor(const QColor &color)
{
    m_symbolColor = color;
    restyleAll();
}

void ComposerStyle::setLinkColor(const QColor &color)
{
    m_linkColor = color;
    restyleAll();
}

void ComposerStyle::setCodeBackground(const QColor &color)
{
    m_codeBackground = color;
    restyleAll();
}

void ComposerStyle::setCodeFamily(const QString &family)
{
    m_codeFamily = family;
    restyleAll();
}

void ComposerStyle::parse(int, int removed, int added)
{
    if (m_restyling || (removed == 0 && added == 0) || !document())
        return;
    const QString text = document()->toPlainText();
    const rust::Vec<StyleRun> runs = composer_runs(rust::Slice<const std::uint16_t>(reinterpret_cast<const std::uint16_t *>(text.utf16()), std::size_t(text.size())));
    m_runs.clear();
    m_runs.reserve(runs.size());
    for (const StyleRun &run : runs)
        m_runs.append(Run { int(run.start), int(run.end), run.flags });
}

void ComposerStyle::restyleChanged(int, int removed, int added)
{
    if (m_restyling || (removed == 0 && added == 0) || !document())
        return;
    QScopedValueRollback<bool> restyling(m_restyling, true);
    for (QTextBlock block = document()->begin(); block.isValid(); block = block.next()) {
        const auto *styled = static_cast<LineHash *>(block.userData());
        if (!styled || styled->hash != hashOf(block))
            rehighlightBlock(block);
    }
}

void ComposerStyle::restyleAll()
{
    m_formats.clear();
    m_hidden.clear();
    if (!document())
        return;
    QScopedValueRollback<bool> restyling(m_restyling, true);
    rehighlight();
}

QList<ComposerStyle::Run>::const_iterator ComposerStyle::firstRunIn(const QTextBlock &block) const
{
    const int position = block.position();
    return std::lower_bound(m_runs.cbegin(), m_runs.cend(), position, [](const Run &run, int at) { return run.end <= at; });
}

size_t ComposerStyle::hashOf(const QTextBlock &block) const
{
    const int position = block.position();
    const int end = position + block.length();
    size_t hash = 0;
    for (auto run = firstRunIn(block); run != m_runs.cend() && run->start < end; ++run)
        hash = qHashMulti(hash, run->start - position, run->end - position, run->flags);
    return hash;
}

void ComposerStyle::highlightBlock(const QString &text)
{
    const QTextBlock block = currentBlock();
    const int position = block.position();
    const bool revealed = block.blockNumber() == m_cursorLine;
    for (auto run = firstRunIn(block); run != m_runs.cend() && run->start < position + text.size(); ++run) {
        const int start = run->start - position;
        const int end = std::min(run->end - position, int(text.size()));
        if (!(run->flags & style::symbol) || revealed) {
            setFormat(start, end - start, format(run->flags, revealed));
            continue;
        }
        for (int at = start; at < end;) {
            const int length = text.at(at).isHighSurrogate() && at + 1 < end ? 2 : 1;
            setFormat(at, length, hidden(run->flags, text.mid(at, length)));
            at += length;
        }
    }
    auto *styled = static_cast<LineHash *>(currentBlockUserData());
    if (!styled) {
        styled = new LineHash;
        setCurrentBlockUserData(styled);
    }
    styled->hash = hashOf(block);
}

QFont ComposerStyle::fontFor(quint16 flags) const
{
    QFont font = document()->defaultFont();
    if (const int level = (flags & style::heading_mask) >> style::heading_shift) {
        const qreal scale = heading_scale(level);
        if (font.pointSizeF() > 0)
            font.setPointSizeF(font.pointSizeF() * scale);
        else
            font.setPixelSize(qRound(font.pixelSize() * scale));
        font.setBold(true);
    }
    if (flags & style::strong)
        font.setBold(true);
    if (flags & style::emphasis)
        font.setItalic(true);
    if (flags & (style::code | style::code_block))
        font.setFamilies({ m_codeFamily });
    return font;
}

QTextCharFormat ComposerStyle::format(quint16 flags, bool revealed)
{
    const quint32 key = flags | (revealed ? 1u << 16 : 0u);
    if (const auto known = m_formats.constFind(key); known != m_formats.cend())
        return *known;
    QTextCharFormat format;
    if (flags & font_bits)
        format.setFont(fontFor(flags));
    if (flags & style::strike)
        format.setFontStrikeOut(true);
    if (flags & style::code)
        format.setBackground(m_codeBackground);
    if (flags & style::link) {
        format.setForeground(m_linkColor);
        format.setFontUnderline(true);
    }
    if ((flags & style::block_symbol) || ((flags & style::symbol) && revealed))
        format.setForeground(m_symbolColor);
    m_formats.insert(key, format);
    return format;
}

QTextCharFormat ComposerStyle::hidden(quint16 flags, const QString &character)
{
    const auto key = qMakePair(flags, character);
    if (const auto known = m_hidden.constFind(key); known != m_hidden.cend())
        return *known;
    QTextCharFormat format = this->format(flags, false);
    format.setForeground(Qt::transparent);
    // Letter spacing is added to each character's own width: minus that
    // width leaves none.
    format.setFontLetterSpacingType(QFont::AbsoluteSpacing);
    format.setFontLetterSpacing(-QFontMetricsF(fontFor(flags)).horizontalAdvance(character));
    m_hidden.insert(key, format);
    return format;
}

void register_composer_style()
{
    qmlRegisterType<ComposerStyle>("kapelle.compose", 1, 0, "ComposerStyle");
}

rust::Vec<double> probe_widths(rust::Str text, std::int32_t cursor_line, double point_size, std::int32_t at, std::int32_t remove, rust::Str insert, double resize)
{
    if (!QCoreApplication::instance()) {
        if (qEnvironmentVariableIsEmpty("QT_QPA_PLATFORM"))
            qputenv("QT_QPA_PLATFORM", "offscreen");
        static int argc = 1;
        static char name[] = "kapelle-probe";
        static char *argv[] = { name, nullptr };
        new QGuiApplication(argc, argv);
    }
    QTextDocument document;
    // A document signals no change before it has a layout, and a text
    // area's always has one: then each edit is signalled as it is made.
    document.documentLayout();
    QFont font = document.defaultFont();
    font.setPointSizeF(point_size);
    document.setDefaultFont(font);
    ComposerStyle style;
    style.setFont(font);
    style.attach(&document);
    document.setPlainText(QString::fromUtf8(text.data(), qsizetype(text.size())));
    style.setCursorPosition(cursor_line < 0 ? -1 : document.findBlockByNumber(cursor_line).position());
    QTextCursor cursor(&document);
    cursor.setPosition(at);
    if (remove > 0) {
        cursor.setPosition(at + remove, QTextCursor::KeepAnchor);
        cursor.removeSelectedText();
    }
    if (!insert.empty())
        cursor.insertText(QString::fromUtf8(insert.data(), qsizetype(insert.size())));
    if (resize > 0) {
        font.setPointSizeF(resize);
        document.setDefaultFont(font);
        style.setFont(font);
    }
    // Lays it all out.
    document.documentLayout()->documentSize();
    rust::Vec<double> widths;
    for (QTextBlock block = document.begin(); block.isValid(); block = block.next()) {
        const QTextLayout *layout = block.layout();
        widths.push_back(layout && layout->lineCount() > 0 ? layout->lineAt(0).naturalTextWidth() : 0.0);
    }
    return widths;
}

} // namespace kapelle
