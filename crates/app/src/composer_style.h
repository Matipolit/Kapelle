// The composer's Markdown drawn as it will look: see composer_style.rs and
// composer_highlighter.h.
#pragma once

#include <cstdint>

#include "rust/cxx.h"

namespace kapelle {

void register_composer_style();
rust::Vec<double> probe_widths(rust::Str text, std::int32_t cursor_line, double point_size, std::int32_t at, std::int32_t remove, rust::Str insert, double resize);

} // namespace kapelle
