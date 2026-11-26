// An image on the clipboard, encoded to go with a message: see clipboard.rs.
#pragma once

#include <cstdint>

#include "rust/cxx.h"

namespace kapelle {

rust::Vec<std::uint8_t> clipboard_image(rust::String &media_type);
rust::Vec<std::uint8_t> image_from_offer(rust::Str text, bool with_image, rust::String &media_type);
rust::Vec<std::uint8_t> encode_rgba(std::uint32_t width, std::uint32_t height, rust::Slice<const std::uint8_t> pixels, rust::String &media_type);

} // namespace kapelle
