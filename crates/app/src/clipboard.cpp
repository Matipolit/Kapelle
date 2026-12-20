// See clipboard.rs.

#include "kapelle/src/clipboard.h"

#include <algorithm>

#include <QBuffer>
#include <QClipboard>
#include <QGuiApplication>
#include <QImage>
#include <QImageReader>
#include <QMimeData>
#include <QPainter>

namespace kapelle {

namespace {

// Matches clipboard.rs's MAX_EDGE.
const int max_edge = 2000;
// What a PNG may weigh before it goes as a JPEG instead: its base64 stays
// under the 5 MB Claude takes.
const qsizetype max_bytes = 3750000;

QByteArray save(const QImage &image, const char *format, int quality)
{
    QByteArray bytes;
    QBuffer buffer(&bytes);
    buffer.open(QIODevice::WriteOnly);
    image.save(&buffer, format, quality);
    return bytes;
}

rust::Vec<std::uint8_t> encode(QImage image, rust::String &media_type)
{
    rust::Vec<std::uint8_t> out;
    if (image.isNull())
        return out;
    if (image.width() > max_edge || image.height() > max_edge)
        image = image.scaled(max_edge, max_edge, Qt::KeepAspectRatio, Qt::SmoothTransformation);
    QByteArray bytes = save(image, "PNG", -1);
    media_type = "image/png";
    if (bytes.size() > max_bytes) {
        // A JPEG has no transparency: what is see-through is on white.
        QImage flat(image.size(), QImage::Format_RGB32);
        flat.fill(Qt::white);
        QPainter(&flat).drawImage(0, 0, image);
        for (int quality : { 85, 70, 50 }) {
            bytes = save(flat, "JPEG", quality);
            if (bytes.size() <= max_bytes)
                break;
        }
        media_type = "image/jpeg";
    }
    out.reserve(bytes.size());
    for (char byte : bytes)
        out.push_back(static_cast<std::uint8_t>(byte));
    return out;
}

// The image `data` offers, encoded; none when it offers text as well:
// what is copied with words (cells, a document) is pasted as words.
rust::Vec<std::uint8_t> image_of(const QMimeData *data, rust::String &media_type)
{
    if (!data || !data->hasImage() || !data->text().trimmed().isEmpty())
        return {};
    return encode(qvariant_cast<QImage>(data->imageData()), media_type);
}

} // namespace

rust::Vec<std::uint8_t> clipboard_image(rust::String &media_type)
{
    return image_of(QGuiApplication::clipboard()->mimeData(), media_type);
}

void set_selection_text(rust::Str text)
{
    QClipboard *clipboard = QGuiApplication::clipboard();
    if (clipboard->supportsSelection())
        clipboard->setText(QString::fromUtf8(text.data(), qsizetype(text.size())), QClipboard::Selection);
}

rust::Vec<std::uint8_t> image_from_offer(rust::Str text, bool with_image, rust::String &media_type)
{
    QMimeData data;
    if (!text.empty())
        data.setText(QString::fromUtf8(text.data(), qsizetype(text.size())));
    if (with_image) {
        QImage image(40, 30, QImage::Format_RGB32);
        image.fill(Qt::red);
        data.setImageData(image);
    }
    return image_of(&data, media_type);
}

rust::Vec<std::uint8_t> image_file(rust::Str path, rust::String &media_type)
{
    QImageReader reader(QString::fromUtf8(path.data(), qsizetype(path.size())));
    // A photo turned as its camera says.
    reader.setAutoTransform(true);
    return encode(reader.read(), media_type);
}

rust::Vec<std::uint8_t> image_bytes(rust::Slice<const std::uint8_t> bytes, rust::String &media_type)
{
    QImage image;
    image.loadFromData(bytes.data(), int(bytes.size()));
    return encode(image, media_type);
}

rust::Vec<std::uint8_t> decode_rgba(rust::Slice<const std::uint8_t> bytes, std::uint32_t max_edge, std::uint32_t &width, std::uint32_t &height)
{
    QImage image;
    if (!image.loadFromData(bytes.data(), int(bytes.size())))
        return {};
    // Shrunk to `max_edge` (0: as it is) before it goes to the GPU: a thumbnail needs no more.
    if (max_edge > 0 && std::uint32_t(std::max(image.width(), image.height())) > max_edge)
        image = image.scaled(int(max_edge), int(max_edge), Qt::KeepAspectRatio, Qt::SmoothTransformation);
    image = image.convertToFormat(QImage::Format_RGBA8888_Premultiplied);
    width = std::uint32_t(image.width());
    height = std::uint32_t(image.height());
    rust::Vec<std::uint8_t> out;
    out.reserve(std::size_t(width) * height * 4);
    for (int y = 0; y < image.height(); ++y) {
        const uchar *line = image.constScanLine(y);
        for (std::size_t i = 0; i < std::size_t(width) * 4; ++i)
            out.push_back(line[i]);
    }
    return out;
}

rust::Vec<std::uint8_t> encode_rgba(std::uint32_t width, std::uint32_t height, rust::Slice<const std::uint8_t> pixels, rust::String &media_type)
{
    if (pixels.size() != std::size_t(width) * height * 4)
        return {};
    QImage image(pixels.data(), int(width), int(height), int(width) * 4, QImage::Format_RGBA8888);
    // `image` only borrows the pixels: a copy, before they are gone.
    return encode(image.copy(), media_type);
}

} // namespace kapelle
