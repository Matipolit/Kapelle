// See clipboard.rs.

#include "kapelle/src/clipboard.h"

#include <QBuffer>
#include <QClipboard>
#include <QGuiApplication>
#include <QImage>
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

} // namespace

rust::Vec<std::uint8_t> clipboard_image(rust::String &media_type)
{
    const QMimeData *data = QGuiApplication::clipboard()->mimeData();
    if (!data || !data->hasImage())
        return {};
    return encode(qvariant_cast<QImage>(data->imageData()), media_type);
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
